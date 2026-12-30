//! What programs can ask of the kernel. See the `abi` crate for the interface.

use crate::{
    interrupts, ipc,
    kernel::{self, Kernel},
    port::{inb, inl, inw, outb, outl, outw},
    serial, smp,
    thread::{self, ExitStatus, Program, Progress},
    timer,
    trap::TrapFrame,
};
use abi::Error;
use kcore::{
    capability::{Capability, Object, Rights},
    object::Kind,
    paging::Access,
    schedule::Urgency,
};

pub fn handle(frame: *mut TrapFrame) {
    // SAFETY: this is the current thread's frame, and it isn't blocked yet, so
    // nothing else writes to it.
    let (number, [a, b, c, d, e, f]) = unsafe {
        let f = &*frame;
        (f.rax, [f.rdi, f.rsi, f.rdx, f.r10, f.r8, f.r9])
    };
    // Syscalls that return nothing, or that write to the frame themselves.
    let result = match number {
        abi::ON_FAULT => thread::on_fault(a, b),
        abi::FAULT_DONE => match thread::fault_done(a) {
            // SAFETY: as above. This replaces all of it, `rax` included.
            Ok(before) => return unsafe { frame.write(before) },
            Err(error) => Err(error),
        },
        abi::EXIT => thread::exit(ExitStatus::Exited(a)),
        abi::YIELD => {
            thread::yield_now();
            Ok(())
        }
        abi::LOG => log(a, b, c),
        abi::CALL => ipc::call(a),
        abi::RECV => ipc::receive(a),
        abi::RECV_OR_WAIT => ipc::receive_or_wait(a, b),
        abi::REPLY => ipc::reply(),
        abi::REPLY_RECV => ipc::reply_receive(a),
        abi::NOTIFY => ipc::notify(a),
        abi::WAIT => ipc::wait(a),
        abi::STATUS => status(a).map(|[state, code, error, address]| {
            // SAFETY: as above.
            unsafe {
                (*frame).rdi = state;
                (*frame).rsi = code;
                (*frame).rdx = error;
                (*frame).r10 = address;
            }
        }),
        abi::CPU_TIME => cpu_time(a).map(|time| {
            // SAFETY: as above.
            unsafe { (*frame).rdi = time };
        }),
        abi::WATCH => watch(a, b),
        abi::SET_URGENCY => set_urgency(a, b, c),
        abi::SET_THREAD_POINTER => thread::set_thread_pointer(a),
        abi::BIND => bind(a, b),
        abi::SCREEN => kernel::with(|k| k.screen(a, Rights::READ)).map(|screen| {
            // SAFETY: as above.
            unsafe {
                (*frame).rdi = screen.width;
                (*frame).rsi = screen.height;
                (*frame).rdx = screen.row;
                (*frame).r10 = screen.pages();
            }
        }),
        abi::FILE => kernel::with(|k| k.file(a)).map(|(name, contents)| {
            let word = |at| u64::from_le_bytes(core::array::from_fn(|i| name[at + i]));
            // SAFETY: as above.
            unsafe {
                (*frame).rdi = contents.len() as u64;
                (*frame).rsi = word(0);
                (*frame).rdx = word(8);
            }
        }),
        abi::PORT_EXCHANGE => kernel::with(|k| exchange_port(k, a, b, [c, d, e])).map(|values| {
            let [a, b, c, d] = values.map(u64::from);
            // SAFETY: as above.
            unsafe {
                (*frame).rdi = a;
                (*frame).rsi = b;
                (*frame).rdx = c;
                (*frame).r10 = d;
            }
        }),
        abi::CLOCK => {
            // SAFETY: as above.
            unsafe {
                (*frame).rdi = timer::clock();
                (*frame).rsi = timer::date_at_boot();
                [(*frame).rdx, (*frame).r10] = timer::step();
            }
            Ok(())
        }
        abi::CPUS => {
            // SAFETY: as above.
            unsafe { (*frame).rdi = smp::count() as u64 };
            Ok(())
        }
        abi::SET_VIEW => thread::set_view(a),
        abi::SLEEP => {
            thread::sleep(a);
            Ok(())
        }
        _ => kernel::with(|kernel| match number {
            abi::RETYPE => retype(kernel, a, b, c).map(Some),
            abi::RESET => {
                let region = kernel.find(a, Kind::Untyped, Rights::WRITE)?;
                kernel.reset(region).map(|()| None)
            }
            abi::REGION_AT => {
                let outer = kernel.find(a, Kind::Untyped, Rights::WRITE)?;
                let offset = u32::try_from(b).map_err(|_| Error::BadArgument)?;
                let inner = kernel.objects.region_at(outer, offset as usize);
                let inner = Capability::new(Object::Memory(inner.ok_or(Error::BadArgument)?));
                kernel
                    .insert(thread::program().capabilities, inner)
                    .map(Some)
            }
            abi::COPY => kernel.copy(a, Rights::from_bits(b as u8), c, d).map(Some),
            abi::NARROW => kernel.narrow(a, b, c).map(Some),
            abi::DELETE => kernel
                .with_table(thread::program().capabilities, |table| table.remove(a))
                .map(|()| None)
                .map_err(kernel::lookup_error),
            abi::MAP => map(kernel, a, b, c, d).map(|()| None),
            abi::MAP_REGION => {
                let space = kernel.find_space(a)?;
                let region = kernel.find(b, Kind::Untyped, Rights::READ)?;
                let access = match f {
                    abi::access::READ => Access::Read,
                    abi::access::EXECUTE => Access::Execute,
                    _ => return Err(Error::BadArgument),
                };
                kernel
                    .map_region(space, region, c, d, e, access)
                    .map(|()| None)
            }
            abi::UNMAP => {
                let space = kernel.find_space(a)?;
                kernel.unmap(space, b, c).map(|()| None)
            }
            abi::PROTECT => {
                let space = kernel.find_space(a)?;
                let access = changed_access(d)?;
                kernel.protect(space, b, c, access).map(|()| None)
            }
            abi::MOVE => {
                let space = kernel.find_space(a)?;
                let access = changed_access(e)?;
                kernel.move_pages(space, b, c, d, access).map(|()| None)
            }
            abi::SECOND_VIEW => {
                let of = kernel.find_space(a)?;
                let memory = kernel.find(c, Kind::Untyped, Rights::WRITE)?;
                let result = match b {
                    abi::NO_CAPABILITY => kernel.add_to_view(of, memory),
                    _ => kernel.add_view(of, kernel.find_space(b)?, memory, d, e),
                };
                result.map(|()| None)
            }
            abi::MAP_TABLE => {
                let space = kernel.find_space(a)?;
                let table = kernel.find(b, Kind::PageTable, Rights::WRITE)?;
                let result = kernel.map_table(space, table, c);
                result.map(|()| None).map_err(kernel::map_error)
            }
            abi::MAP_SCREEN => {
                let space = kernel.find_space(a)?;
                let screen = kernel.screen(b, Rights::READ.union(Rights::WRITE))?;
                kernel.map_screen(space, screen, c, d).map(|()| None)
            }
            abi::MAP_FILE => {
                let space = kernel.find_space(a)?;
                let (_, file) = kernel.file(b)?;
                kernel.map_file(space, file, c, d).map(|()| None)
            }
            abi::MAP_REGISTERS => {
                let space = kernel.find_space(a)?;
                kernel.map_registers(space, b, c, d).map(|()| None)
            }
            abi::FIRMWARE_TABLES => kernel.firmware_tables(a).map(Some),
            abi::MAP_FIRMWARE => {
                let space = kernel.find_space(a)?;
                kernel.map_firmware(space, b, c, d).map(|()| None)
            }
            abi::FRAME_ADDRESS => {
                kernel.check_device(a, Rights::READ, |object| object == Object::Dma)?;
                let both = Rights::READ.union(Rights::WRITE);
                let frame = kernel.find(b, Kind::Frame, both)?;
                Ok(Some(frame.frame().address()))
            }
            abi::START => {
                let thread = kernel.find(a, Kind::Thread, Rights::WRITE)?;
                let program = Program {
                    space: kernel.find_space(b)?,
                    capabilities: match c {
                        // The caller can already use everything in it.
                        abi::OWN_TABLE => thread::program().capabilities,
                        _ => kernel.find(c, Kind::Capabilities, Rights::WRITE)?,
                    },
                    entry: d,
                    stack: e,
                    argument: f,
                };
                kernel.start(thread, program).map(|()| None)
            }
            abi::ACKNOWLEDGE => {
                interrupts::unmask(line(kernel, a)?);
                Ok(None)
            }
            abi::PORT_READ => {
                let port = port(kernel, a, b, Rights::READ)?;
                // SAFETY: init decides which programs get a device's ports. Some
                // can make a device change any memory, such as those of the PCI
                // bus. Whoever gets those is trusted like the kernel.
                Ok(Some(u64::from(unsafe { inb(port) })))
            }
            abi::PORT_WRITE => {
                let port = port(kernel, a, b, Rights::WRITE)?;
                let value = u8::try_from(c).map_err(|_| Error::BadArgument)?;
                // SAFETY: as above.
                unsafe { outb(port, value) };
                Ok(None)
            }
            abi::PORT_WRITE_16 => {
                let port = port(kernel, a, b, Rights::WRITE)?;
                self::port(kernel, a, u64::from(port) + 1, Rights::WRITE)?;
                let value = u16::try_from(c).map_err(|_| Error::BadArgument)?;
                // SAFETY: as above.
                unsafe { outw(port, value) };
                Ok(None)
            }
            abi::PORT_READ_16 => {
                let port = port(kernel, a, b, Rights::READ)?;
                self::port(kernel, a, u64::from(port) + 1, Rights::READ)?;
                // SAFETY: as above.
                Ok(Some(u64::from(unsafe { inw(port) })))
            }
            abi::PORT_READ_32 => {
                let port = four_ports(kernel, a, b, Rights::READ)?;
                // SAFETY: as above.
                Ok(Some(u64::from(unsafe { inl(port) })))
            }
            abi::PORT_WRITE_32 => {
                let port = four_ports(kernel, a, b, Rights::WRITE)?;
                let value = u32::try_from(c).map_err(|_| Error::BadArgument)?;
                // SAFETY: as above.
                unsafe { outl(port, value) };
                Ok(None)
            }
            _ => Err(Error::UnknownSyscall),
        })
        .map(|value| {
            if let Some(value) = value {
                // SAFETY: as above.
                unsafe { (*frame).rdi = value };
            }
        }),
    };
    let code = result.map_or_else(|error| error as u64, |()| 0);
    // SAFETY: the thread is running again, so nothing else writes to its frame.
    unsafe { (*frame).rax = code };
}

fn log(handle: u64, address: u64, length: u64) -> Result<(), Error> {
    let mut buffer = [0; abi::MAX_LOG];
    let text = usize::try_from(length)
        .ok()
        .and_then(|length| buffer.get_mut(..length))
        .ok_or(Error::TooLong)?;
    kernel::with(|kernel| {
        kernel.check_device(handle, Rights::WRITE, |object| object == Object::Log)?;
        kernel.read(thread::program().space, address, text)
    })?;
    serial::write_untrusted(text);
    Ok(())
}

fn retype(kernel: &mut Kernel, region: u64, kind: u64, size: u64) -> Result<u64, Error> {
    let region = kernel.find(region, Kind::Untyped, Rights::WRITE)?;
    let kind = match kind {
        abi::kind::UNTYPED => Kind::Untyped,
        abi::kind::FRAME => Kind::Frame,
        abi::kind::PAGE_TABLE => Kind::PageTable,
        abi::kind::SPACE => Kind::Space,
        abi::kind::CAPABILITIES => Kind::Capabilities,
        abi::kind::THREAD => Kind::Thread,
        abi::kind::ENDPOINT => Kind::Endpoint,
        abi::kind::NOTIFICATION => Kind::Notification,
        _ => return Err(Error::BadArgument),
    };
    let size = u32::try_from(size).map_err(|_| Error::OutOfMemory)?;
    let table = thread::program().capabilities;
    // First, because an object without a handle would be lost.
    if kernel.with_table(table, |table| table.is_full()) {
        return Err(Error::TableFull);
    }
    let id = kernel.retype(region, kind, size)?;
    kernel.insert(table, Capability::new(Object::Memory(id)))
}

fn map(kernel: &mut Kernel, space: u64, handle: u64, page: u64, access: u64) -> Result<(), Error> {
    let access = match access {
        abi::access::READ => Access::Read,
        abi::access::READ_WRITE => Access::ReadWrite,
        abi::access::EXECUTE => Access::Execute,
        _ => return Err(Error::BadArgument),
    };
    let space = kernel.find_space(space)?;
    let what = kernel.look_up(|objects, table| objects.mappable(table, handle, access))?;
    kernel.map(space, page, what).map_err(kernel::map_error)
}

/// What a program wants to do with a page that it has.
fn changed_access(access: u64) -> Result<Access, Error> {
    Ok(match access {
        abi::access::READ => Access::Read,
        abi::access::READ_WRITE => Access::ReadWrite,
        abi::access::EXECUTE => Access::Execute,
        abi::access::NONE => Access::None,
        _ => return Err(Error::BadArgument),
    })
}

fn watch(thread: u64, notification: u64) -> Result<(), Error> {
    let (thread, watcher) = kernel::with(|kernel| {
        let thread = kernel.find(thread, Kind::Thread, Rights::READ)?;
        let watcher = kernel.look_up(|objects, table| objects.notifier(table, notification))?;
        Ok((thread, watcher))
    })?;
    thread::watch(thread, watcher)
}

fn status(thread: u64) -> Result<[u64; 4], Error> {
    let thread = kernel::with(|kernel| kernel.find(thread, Kind::Thread, Rights::READ))?;
    Ok(match thread::progress(thread).ok_or(Error::BadHandle)? {
        Progress::NotStarted => [abi::state::NOT_STARTED, 0, 0, 0],
        Progress::Running => [abi::state::RUNNING, 0, 0, 0],
        Progress::Ended(ExitStatus::Exited(code)) => [abi::state::EXITED, code, 0, 0],
        Progress::Ended(ExitStatus::Killed(fault)) => [
            abi::state::KILLED,
            fault.vector,
            fault.error,
            fault.address.unwrap_or(0),
        ],
    })
}

fn cpu_time(thread: u64) -> Result<u64, Error> {
    let slot = if thread == abi::OWN_THREAD {
        thread::current()
    } else {
        let find = |kernel: &mut Kernel| kernel.find(thread, Kind::Thread, Rights::READ);
        thread::slot(kernel::with(find)?).ok_or(Error::BadHandle)?
    };
    Ok(thread::cpu_time(slot))
}

fn set_urgency(thread: u64, level: u64, allowed: u64) -> Result<(), Error> {
    let urgency = Urgency::new(level).ok_or(Error::BadArgument)?;
    let slot = if thread == abi::OWN_THREAD {
        thread::current()
    } else {
        let find = |kernel: &mut Kernel| kernel.find(thread, Kind::Thread, Rights::WRITE);
        thread::find(kernel::with(find)?).ok_or(Error::BadHandle)?
    };
    if urgency > thread::urgency(slot) {
        kernel::with(|kernel| {
            kernel.check_device(
                allowed,
                Rights::WRITE,
                |object| matches!(object, Object::Urgency(levels) if levels.contains(level as u32)),
            )
        })?;
    }
    thread::set_urgency(slot, urgency);
    Ok(())
}

fn bind(interrupt: u64, notification: u64) -> Result<(), Error> {
    let (line, to) = kernel::with(|kernel| {
        let line = line(kernel, interrupt)?;
        let to = kernel.look_up(|objects, table| objects.notifier(table, notification))?;
        Ok((line, to))
    })?;
    interrupts::bind(line, to);
    Ok(())
}

/// The interrupt line that a handle names.
fn line(kernel: &Kernel, handle: u64) -> Result<u16, Error> {
    let mut line = None;
    kernel.check_device(handle, Rights::WRITE, |object| match object {
        Object::Interrupts(span) => {
            line = span.single().and_then(|line| u16::try_from(line).ok());
            true
        }
        _ => false,
    })?;
    line.filter(|&line| interrupts::is_available(line))
        .ok_or(Error::BadArgument)
}

fn exchange_port(
    kernel: &Kernel,
    handle: u64,
    first: u64,
    values: [u64; 3],
) -> Result<[u32; 4], Error> {
    let both = Rights::READ.union(Rights::WRITE);
    let first = four_ports(kernel, handle, first, both)?;
    let mut registers = [0; 3];
    for (register, value) in registers.iter_mut().zip(values) {
        *register = u32::try_from(value).map_err(|_| Error::BadArgument)?;
    }
    // SAFETY: as for `PORT_READ`. Init must not give out ports of a hypervisor
    // that can change memory either.
    Ok(unsafe { crate::port::exchange(first, registers) })
}

fn port(kernel: &Kernel, handle: u64, port: u64, needed: Rights) -> Result<u16, Error> {
    let port = u16::try_from(port).map_err(|_| Error::BadArgument)?;
    let mut covered = false;
    kernel.check_device(handle, needed, |object| match object {
        Object::Ports(span) => {
            covered = span.contains(port.into());
            true
        }
        _ => false,
    })?;
    if covered && !is_kernel_port(port) {
        Ok(port)
    } else {
        Err(Error::BadArgument)
    }
}

/// Checks a port and the three after it.
fn four_ports(kernel: &Kernel, handle: u64, first: u64, needed: Rights) -> Result<u16, Error> {
    let port = port(kernel, handle, first, needed)?;
    for next in 1..4 {
        self::port(kernel, handle, first + next, needed)?;
    }
    Ok(port)
}

/// The interrupt controllers, the timer and COM1 stay with the kernel.
const fn is_kernel_port(port: u16) -> bool {
    matches!(port, 0x20..=0x21 | 0xa0..=0xa1 | 0x40..=0x43 | 0x3f8..=0x3ff)
}
