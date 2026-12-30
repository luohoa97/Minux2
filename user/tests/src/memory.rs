//! Capabilities, untyped memory, mappings and devices.

use crate::{PROBE, Tests, check, log, ok};
use abi::{Error, FRAME_SIZE, access, init, kind, rights};
use rt::{
    Notification,
    loader::{Child, WINDOW, read_shared, write_shared},
    object::{
        Status, acknowledge, bind, copy, copy_to, delete, frame_address, make, make_region, map,
        map_region, map_registers, map_table, move_pages, narrow, port_read, port_read_32,
        port_write, port_write_16, port_write_32, protect, region_at, reset, status, unmap, watch,
    },
    syscall,
};

/// A copy never has more than the original.
pub fn capabilities(t: &mut Tests) {
    let notification = ok(make(t.memory, kind::NOTIFICATION));
    let send = ok(copy(notification, rights::SEND, 2));
    ok(Notification(send).notify());
    check(Notification(notification).wait(), Ok(2));
    check(Notification(send).wait(), Err(Error::MissingRight));

    // Asking for more rights gets none, and a badge stays.
    let greedy = ok(copy(send, u8::MAX, 0));
    check(Notification(greedy).wait(), Err(Error::MissingRight));
    ok(Notification(greedy).notify());
    check(Notification(notification).wait(), Ok(2));
    check(copy(send, rights::SEND, 3), Err(Error::HasBadge));

    // Another table needs the write right on it, and the grant right.
    let table = ok(make(t.memory, kind::CAPABILITIES));
    let read_only = ok(copy(table, rights::READ, 0));
    let error = copy_to(table, send, rights::SEND, 0);
    check(error, Err(Error::MissingRight));
    let error = copy_to(read_only, notification, rights::SEND, 0);
    check(error, Err(Error::MissingRight));
    check(copy_to(table, notification, rights::SEND, 0), Ok(0));
    check(copy_to(table, notification, rights::SEND, 0), Ok(1));

    // Handles name one kind of object, and stop working when deleted.
    check(Notification(table).notify(), Err(Error::BadHandle));
    check(make(notification, kind::FRAME), Err(Error::BadHandle));
    ok(delete(send));
    check(Notification(send).notify(), Err(Error::BadHandle));
    check(delete(send), Err(Error::BadHandle));
    check(delete(u64::MAX - 1), Err(Error::BadHandle));

    // A full table refuses new objects, and doesn't lose any.
    let region = ok(make_region(t.memory, 3));
    while copy(notification, rights::SEND, 1).is_ok() {}
    let full = copy(notification, rights::SEND, 1);
    check(full, Err(Error::TableFull));
    check(make(region, kind::FRAME), Err(Error::TableFull));
    ok(delete(greedy));
    let first = ok(make(region, kind::FRAME));
    ok(delete(first));
    let second = ok(make(region, kind::FRAME));
    ok(delete(second));
    // The two frames are used up, although nothing names them any more.
    check(make(region, kind::FRAME), Err(Error::OutOfMemory));
}

/// Memory gets reused only when nothing can reach it any more.
pub fn regions(t: &mut Tests) {
    let region = ok(make_region(t.memory, 16));
    let read_only = ok(copy(region, rights::READ, 0));
    check(make(read_only, kind::FRAME), Err(Error::MissingRight));
    check(reset(read_only), Err(Error::MissingRight));
    check(make(region, 99), Err(Error::BadArgument));
    check(make_region(region, 16), Err(Error::OutOfMemory));
    check(make_region(region, u64::MAX), Err(Error::OutOfMemory));
    check(make_region(region, 0), Err(Error::BadArgument));

    // A frame that is mapped outside the region keeps it from being reset.
    let frame = ok(make(region, kind::FRAME));
    ok(write_shared(init::SPACE, frame, b"secret"));
    // SAFETY: the window is free, and nothing refers to the memory.
    ok(unsafe { map(init::SPACE, frame, WINDOW, access::READ) });
    check(reset(region), Err(Error::InUse));
    // SAFETY: as above.
    ok(unsafe { unmap(init::SPACE, WINDOW) });
    shared_regions(region, read_only, frame);
    let inner = ok(make_region(region, 4));
    let nested = ok(make(inner, kind::NOTIFICATION));
    // The frame is at 1, and this region after it.
    let found = ok(region_at(region, 2));
    ok(make(found, kind::FRAME));
    for (outer, offset, error) in [
        (region, 0, Error::BadArgument),
        (region, 1, Error::BadArgument),
        (region, 3, Error::BadArgument),
        (region, u64::MAX, Error::BadArgument),
        (read_only, 2, Error::MissingRight),
        (nested, 1, Error::BadHandle),
    ] {
        check(region_at(outer, offset), Err(error));
    }
    ok(reset(region));
    check(make(found, kind::FRAME), Err(Error::BadHandle));

    // Every old handle is dead, even for the same memory and kind.
    let mut text = [1; 6];
    let error = read_shared(init::SPACE, frame, &mut text);
    check(error, Err(Error::BadHandle));
    check(make(inner, kind::FRAME), Err(Error::BadHandle));
    check(Notification(nested).notify(), Err(Error::BadHandle));
    let new = ok(make(region, kind::FRAME));
    let error = read_shared(init::SPACE, frame, &mut text);
    check(error, Err(Error::BadHandle));
    // The new one doesn't show what was there before.
    ok(read_shared(init::SPACE, new, &mut text));
    check(text, [0; 6]);

    // Destroying a space that a thread outside still uses would crash it.
    let memory = ok(make_region(t.memory, 64));
    let child = ok(Child::load(init::SPACE, memory, PROBE));
    let outside = ok(make_region(t.memory, 8));
    let thread = ok(make(outside, kind::THREAD));
    check(ok(status(thread)), Status::NotStarted);
    ok(child.with_thread(thread).start(10));
    check(reset(memory), Err(Error::InUse));
    check(ok(status(thread)), Status::Running);
    // The memory's own thread is gone now, though its handle is still there.
    check(status(child.thread), Err(Error::BadHandle));
    check(watch(child.thread, t.ended), Err(Error::BadHandle));
    check(child.start(10), Err(Error::BadHandle));
    ok(reset(outside));
    ok(reset(memory));
    log!("old handles are dead");
}

/// The right to read a region is enough to read its frames, and for nothing else. The first
/// object in `region` must be `frame`, which starts with a secret.
fn shared_regions(region: u64, read_only: u64, frame: u64) {
    // SAFETY: the window is free, and nothing refers to the memory.
    let try_map = |region, address, first, count, access| unsafe {
        map_region(init::SPACE, region, address, first, count, access)
    };
    ok(try_map(read_only, WINDOW, 1, 1, access::READ));
    // SAFETY: it's mapped, and nobody writes to it meanwhile.
    let text = unsafe { (WINDOW as *const [u8; 6]).read_volatile() };
    check(&text, b"secret");
    // SAFETY: this must fail.
    let error = unsafe { protect(init::SPACE, WINDOW, 1, access::READ_WRITE) };
    check(error, Err(Error::MissingRight));
    let error = try_map(read_only, WINDOW, 1, 1, access::READ);
    check(error, Err(Error::AlreadyMapped));
    check(reset(region), Err(Error::InUse));
    // SAFETY: nothing refers to it.
    ok(unsafe { unmap(init::SPACE, WINDOW) });

    let nothing = ok(copy(region, 0, 0));
    for (region, first, count, access, error) in [
        (nothing, 1, 1, access::READ, Error::MissingRight),
        (frame, 1, 1, access::READ, Error::BadHandle),
        (region, 1, 1, access::READ_WRITE, Error::BadArgument),
        (region, 1, 1, access::NONE, Error::BadArgument),
        (region, 0, 1, access::READ, Error::BadArgument),
        (region, 2, 1, access::READ, Error::BadArgument),
        // One of the two isn't there, so none gets mapped.
        (region, 1, 2, access::READ, Error::BadArgument),
        (region, u64::MAX, 1, access::READ, Error::BadArgument),
        (region, 1, 0, access::READ, Error::BadArgument),
        (region, 1, u64::MAX, access::READ, Error::BadArgument),
    ] {
        let result = try_map(region, WINDOW, first, count, access);
        check(result, Err(error));
    }
    // SAFETY: this must fail.
    let error = unsafe { unmap(init::SPACE, WINDOW) };
    check(error, Err(Error::BadArgument));
    ok(delete(nothing));
}

pub fn mappings(t: &mut Tests) {
    const FREE: u64 = 0x40_0000_0000;
    let space = ok(make(t.memory, kind::SPACE));
    let frame = ok(make(t.memory, kind::FRAME));
    // SAFETY: nothing runs in that space, and nothing refers to the window.
    let try_map = |space, frame, address, access| unsafe { map(space, frame, address, access) };

    check(
        try_map(space, frame, FREE, access::READ),
        Err(Error::NoPageTable),
    );
    // Three tables, one for each level. Each can only be used once.
    let table = ok(make(t.memory, kind::PAGE_TABLE));
    ok(map_table(space, table, FREE));
    check(map_table(space, table, FREE), Err(Error::AlreadyMapped));
    for _ in 0..2 {
        let error = try_map(space, frame, FREE, access::READ);
        check(error, Err(Error::NoPageTable));
        let table = ok(make(t.memory, kind::PAGE_TABLE));
        ok(map_table(space, table, FREE));
    }
    ok(try_map(space, frame, FREE, access::READ));
    let error = try_map(space, frame, FREE, access::READ);
    check(error, Err(Error::AlreadyMapped));

    // The kernel's half, misaligned and impossible addresses are off limits.
    for address in [
        0xffff_ffff_8000_0000,
        0xffff_8000_0000_0000,
        0x8000_0000_0000,
        FREE + 1,
        u64::MAX - FRAME_SIZE + 1,
    ] {
        let error = try_map(space, frame, address, access::READ);
        check(error, Err(Error::BadArgument));
        let table = ok(make(t.memory, kind::PAGE_TABLE));
        check(map_table(space, table, address), Err(Error::BadArgument));
        // SAFETY: this must fail.
        let error = unsafe { unmap(space, address) };
        check(error, Err(Error::BadArgument));
    }

    // A read-only capability can't make a writable mapping.
    let read_only = ok(copy(frame, rights::READ, 0));
    let error = try_map(init::SPACE, read_only, WINDOW, access::READ_WRITE);
    check(error, Err(Error::MissingRight));
    ok(try_map(init::SPACE, read_only, WINDOW, access::READ));
    // SAFETY: as above.
    ok(unsafe { unmap(init::SPACE, WINDOW) });
    check(
        try_map(init::SPACE, frame, WINDOW, 3),
        Err(Error::BadArgument),
    );
    // Only frames can be mapped, or programs could edit page tables.
    let error = try_map(init::SPACE, table, WINDOW, access::READ);
    check(error, Err(Error::BadHandle));
    let error = try_map(init::SPACE, space, WINDOW, access::READ);
    check(error, Err(Error::BadHandle));

    // A thread can't start at an address that would trip up the kernel.
    let thread = ok(make(t.memory, kind::THREAD));
    let capabilities = ok(make(t.memory, kind::CAPABILITIES));
    let start = |entry, stack| {
        let arguments = [thread, space, capabilities, entry, stack, 0];
        // SAFETY: it would run in another address space.
        unsafe { syscall(abi::START, arguments) }.map(|_| ())
    };
    for bad in [0x8000_0000_0000, 0xffff_ffff_8000_0000, 1 << 63] {
        check(start(bad, FREE), Err(Error::BadArgument));
        check(start(FREE, bad), Err(Error::BadArgument));
    }
    // An address with nothing there only hurts the thread.
    ok(watch(thread, t.ended));
    ok(start(0x5000, FREE));
    check(start(0x5000, FREE), Err(Error::InUse));
    ok(Notification(t.events).wait());
    check(
        ok(status(thread)),
        Status::Killed {
            vector: 14,
            error: 0x14,
            address: 0x5000,
        },
    );
}

/// Devices need a capability that covers them, and some stay with the kernel.
pub fn devices(t: &mut Tests) {
    const SCRATCH: u16 = 0x2ff; // a spare register of the second serial port
    let ports = ok(narrow(init::PORTS, 0x2f8, 0x2ff));
    ok(port_write(ports, SCRATCH, 0x5a));
    check(port_read(ports, SCRATCH), Ok(0x5a));
    check(port_read(ports, 0x2f7), Err(Error::BadArgument));
    check(port_write(ports, 0x300, 0), Err(Error::BadArgument));
    check(narrow(ports, 0x2f8, 0x300), Err(Error::BadArgument));
    check(narrow(ports, 0x2ff, 0x2f8), Err(Error::BadArgument));
    let read_only = ok(copy(ports, rights::READ, 0));
    check(port_read(read_only, SCRATCH), Ok(0x5a));
    let error = port_write(read_only, SCRATCH, 0);
    check(error, Err(Error::MissingRight));
    check(port_read(init::INTERRUPTS, 1), Err(Error::BadHandle));
    // Two bytes at once need both ports.
    ok(port_write_16(ports, SCRATCH - 1, 0x3c << 8));
    check(port_read(ports, SCRATCH), Ok(0x3c));
    let error = port_write_16(ports, SCRATCH, 0);
    check(error, Err(Error::BadArgument));
    let error = port_write_16(read_only, SCRATCH - 1, 0);
    check(error, Err(Error::MissingRight));
    let error = port_write_16(init::PORTS, 0x3f7, 0);
    check(error, Err(Error::BadArgument));

    // The interrupt controllers, the timer and the kernel's serial port.
    for port in [0x20, 0x21, 0x40, 0x43, 0xa0, 0xa1, 0x3f8, 0x3ff] {
        check(port_read(init::PORTS, port), Err(Error::BadArgument));
        check(port_write(init::PORTS, port, 0), Err(Error::BadArgument));
    }

    let notification = ok(make(t.memory, kind::NOTIFICATION));
    for line in [0, 2, 7, 15] {
        let interrupt = ok(narrow(init::INTERRUPTS, line, line));
        check(bind(interrupt, notification), Err(Error::BadArgument));
        check(acknowledge(interrupt), Err(Error::BadArgument));
    }
    // A driver can only bind one line at a time, not a whole range.
    let error = bind(init::INTERRUPTS, notification);
    check(error, Err(Error::BadArgument));
    let mine = ok(narrow(init::INTERRUPTS, 3, 3));
    check(narrow(mine, 4, 4), Err(Error::BadArgument));
    let receive_only = ok(copy(notification, rights::RECV, 0));
    check(bind(mine, receive_only), Err(Error::MissingRight));
    ok(bind(mine, ok(copy(notification, rights::SEND, 1))));
}

pub fn screen(t: &mut Tests) {
    let layout = ok(rt::object::screen(init::SCREEN));
    log!("{layout:?}");
    check(layout.row >= layout.width * 4, true);
    check(rt::object::screen(init::LOG), Err(Error::BadHandle));

    // SAFETY: nothing else uses the window here, and it's only read and written
    // with volatile accesses.
    let map = |space, screen, page| unsafe { rt::object::map_screen(space, screen, WINDOW, page) };
    let read_only = ok(copy(init::SCREEN, rights::READ, 0));
    let write_only = ok(copy(init::SCREEN, rights::WRITE, 0));
    check(rt::object::screen(write_only), Err(Error::MissingRight));
    check(map(init::SPACE, read_only, 0), Err(Error::MissingRight));
    check(map(init::SPACE, write_only, 0), Err(Error::MissingRight));
    // QEMU has room for several pictures.
    let pages = layout.pages;
    check(
        pages * abi::FRAME_SIZE >= 4 * layout.row * layout.height,
        true,
    );
    check(
        map(init::SPACE, init::SCREEN, pages),
        Err(Error::BadArgument),
    );
    let error = map(init::SPACE, init::SCREEN, u64::MAX);
    check(error, Err(Error::BadArgument));

    // What is written to one mapping of a page shows up in another.
    let pixel = WINDOW as *mut u32;
    ok(map(init::SPACE, init::SCREEN, pages - 1));
    // SAFETY: as above.
    unsafe { pixel.write_volatile(0x12_34_56) };
    // SAFETY: nothing uses the page anymore.
    ok(unsafe { unmap(init::SPACE, WINDOW) });
    ok(map(init::SPACE, init::SCREEN, pages - 1));
    // SAFETY: as above. The top byte isn't a color, so it may not be kept.
    check(unsafe { pixel.read_volatile() } & 0xff_ff_ff, 0x12_34_56);

    // The kernel must not read from there itself.
    // SAFETY: the kernel only reads the text.
    let result = unsafe { rt::syscall(abi::LOG, [init::LOG, WINDOW, 4, 0, 0, 0]) };
    check(result, Err(Error::BadAddress));
    // SAFETY: nothing uses the page anymore.
    ok(unsafe { unmap(init::SPACE, WINDOW) });

    // A program can end with the screen still mapped.
    let region = ok(make_region(t.memory, 16));
    let space = ok(make(region, kind::SPACE));
    check(map(space, init::SCREEN, 0), Err(Error::NoPageTable));
    ok(rt::loader::add_tables(region, space, WINDOW));
    ok(map(space, init::SCREEN, 0));
    check(map(space, init::SCREEN, 0), Err(Error::AlreadyMapped));
    ok(reset(region));
    ok(make(region, kind::SPACE));
}

/// The first of these handles, and how many there are.
pub fn files(t: &mut Tests, first: u64, count: u64) {
    let find = |wanted: &[u8]| {
        (first..first + count)
            .find(|handle| ok(rt::object::file(*handle)).1.starts_with(wanted))
            .expect("every image has it")
    };
    let mine = find(b"tests\0");
    let (length, _) = ok(rt::object::file(mine));
    check(rt::object::file(init::SCREEN), Err(Error::BadHandle));
    let blind = ok(copy(mine, rights::ALL & !rights::READ, 0));
    check(rt::object::file(blind), Err(Error::MissingRight));

    // SAFETY: nothing else uses the window here.
    let map = |space, file, page| unsafe { rt::object::map_file(space, file, WINDOW, page) };
    check(map(init::SPACE, blind, 0), Err(Error::MissingRight));
    let pages = length.div_ceil(abi::FRAME_SIZE);
    check(map(init::SPACE, mine, pages), Err(Error::BadArgument));
    check(map(init::SPACE, mine, u64::MAX), Err(Error::BadArgument));
    ok(map(init::SPACE, mine, 0));
    check(map(init::SPACE, mine, 0), Err(Error::AlreadyMapped));
    // SAFETY: it's mapped, and nobody can change it.
    check(unsafe { (WINDOW as *const [u8; 4]).read() }, *b"\x7fELF");
    // It stays as it is, and where it is.
    for access in [access::READ, access::READ_WRITE, access::EXECUTE] {
        // SAFETY: these must fail.
        unsafe {
            let error = protect(init::SPACE, WINDOW, 1, access);
            check(error, Err(Error::MissingRight));
            let error = move_pages(init::SPACE, WINDOW, WINDOW + FRAME_SIZE, 1, access);
            check(error, Err(Error::MissingRight));
        }
    }
    // SAFETY: nothing uses the page anymore.
    ok(unsafe { unmap(init::SPACE, WINDOW) });

    // A program can end with it still mapped, and its memory comes back.
    let region = ok(make_region(t.memory, 16));
    let space = ok(make(region, kind::SPACE));
    ok(rt::loader::add_tables(region, space, WINDOW));
    ok(map(space, mine, pages - 1));
    ok(reset(region));

    // Nobody can write to one.
    let child = ok(Child::load(
        init::SPACE,
        ok(make_region(t.memory, 128)),
        PROBE,
    ));
    ok(rt::loader::add_tables(t.memory, child.space, WINDOW));
    ok(map(child.space, mine, 0));
    ok(child.start(18));
    let ended = loop {
        match ok(rt::object::status(child.thread)) {
            Status::Running => rt::sleep(10),
            ended => break ended,
        }
    };
    check(
        matches!(
            ended,
            Status::Killed {
                address: WINDOW,
                ..
            }
        ),
        true,
    );
}

/// Reads a register of a device on the first PCI bus.
fn read_pci(device: u32, register: u32) -> u32 {
    ok(port_write_32(
        init::PORTS,
        0xcf8,
        1 << 31 | device << 11 | register,
    ));
    ok(port_read_32(init::PORTS, 0xcfc))
}

/// The registers of a device can be mapped, and nothing else can that way.
pub fn registers(t: &mut Tests) {
    // Four bytes at once need all four ports.
    let ports = ok(narrow(init::PORTS, 0xcf8, 0xcfe));
    check(port_read_32(ports, 0xcfc), Err(Error::BadArgument));
    check(port_write_32(ports, 0xcfc, 0), Err(Error::BadArgument));
    let write_only = ok(copy(init::PORTS, rights::WRITE, 0));
    check(port_read_32(write_only, 0xcf8), Err(Error::MissingRight));
    let read_only = ok(copy(init::PORTS, rights::READ, 0));
    check(port_write_32(read_only, 0xcf8, 0), Err(Error::MissingRight));

    // QEMU's screen has some, which say what it is.
    let screen = (0..32).find(|device| read_pci(*device, 0) == 0x1111_1234);
    let screen = screen.expect("QEMU has one");
    let frame = u64::from(read_pci(screen, 0x18)) / abi::FRAME_SIZE;
    log!("registers at frame {frame:#x}");
    let mine = ok(narrow(init::REGISTERS, frame, frame));
    check(narrow(mine, frame, frame + 1), Err(Error::BadArgument));
    // SAFETY: nothing else uses the window here, and it's only read.
    let map = |space, registers, frame| unsafe { map_registers(space, registers, WINDOW, frame) };
    check(map(init::SPACE, mine, frame + 1), Err(Error::BadArgument));
    check(map(init::SPACE, mine, u64::MAX), Err(Error::BadArgument));
    check(map(init::SPACE, init::SCREEN, frame), Err(Error::BadHandle));
    for keep in [rights::READ, rights::WRITE] {
        let less = ok(copy(mine, keep, 0));
        check(map(init::SPACE, less, frame), Err(Error::MissingRight));
    }
    ok(map(init::SPACE, mine, frame));
    check(map(init::SPACE, mine, frame), Err(Error::AlreadyMapped));
    // SAFETY: it's mapped, and reading this one changes nothing.
    let id = unsafe { ((WINDOW + 0x500) as *const u16).read_volatile() };
    check((0xb0c0..=0xb0cf).contains(&id), true);
    // SAFETY: nothing uses the page anymore.
    ok(unsafe { unmap(init::SPACE, WINDOW) });

    // Not the first megabyte, the interrupt controllers, or the screen's pixels.
    let pixels = u64::from(read_pci(screen, 0x10) & !0xf) / abi::FRAME_SIZE;
    for frame in [0, 0xb8, 0xff, 0xf_ec00, 0xf_ee00, pixels, u32::MAX.into()] {
        let error = map(init::SPACE, init::REGISTERS, frame);
        check(error, Err(Error::BadArgument));
    }

    // Nor any memory.
    let frame = ok(make(t.memory, kind::FRAME));
    let address = ok(frame_address(init::DMA, frame));
    check(address % abi::FRAME_SIZE, 0);
    // QEMU has 128 MB here.
    for frame in (0..128 << 20 >> 12).chain([address / abi::FRAME_SIZE]) {
        let error = map(init::SPACE, init::REGISTERS, frame);
        check(error, Err(Error::BadArgument));
    }
    let other = ok(make(t.memory, kind::FRAME));
    check(ok(frame_address(init::DMA, other)) == address, false);
    check(frame_address(init::REGISTERS, frame), Err(Error::BadHandle));
    check(frame_address(init::DMA, t.memory), Err(Error::BadHandle));
    let useless = ok(copy(init::DMA, rights::GRANT, 0));
    check(frame_address(useless, frame), Err(Error::MissingRight));
    let read_only = ok(copy(frame, rights::READ, 0));
    check(
        frame_address(init::DMA, read_only),
        Err(Error::MissingRight),
    );

    // A program can end with registers still mapped.
    let region = ok(make_region(t.memory, 16));
    let space = ok(make(region, kind::SPACE));
    ok(rt::loader::add_tables(region, space, WINDOW));
    let frame = u64::from(read_pci(screen, 0x18)) / abi::FRAME_SIZE;
    ok(map(space, mine, frame));
    ok(reset(region));
    ok(make(region, kind::SPACE));
}
