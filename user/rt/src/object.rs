//! Syscalls that make, share and destroy kernel objects.

use crate::syscall;
use abi::Error;

/// A syscall that can't break this program's memory safety, and returns
/// nothing.
pub(crate) fn simple(number: u64, [a, b, c]: [u64; 3]) -> Result<(), Error> {
    value(number, [a, b, c, 0]).map(|_| ())
}

/// The same for one that returns a value.
pub(crate) fn value(number: u64, [a, b, c, d]: [u64; 4]) -> Result<u64, Error> {
    // SAFETY: the callers only use syscalls that leave this program's memory
    // alone.
    unsafe { syscall(number, [a, b, c, d, 0, 0]) }.map(|[value, ..]| value)
}

/// Where objects can get their memory: a handle to a region of untyped memory, or
/// something that has more than one.
pub trait Source: Copy {
    /// Makes an object, as [`abi::RETYPE`] says, and returns its handle.
    fn retype(self, kind: u64, frames: u64) -> Result<u64, Error>;
}

impl Source for u64 {
    fn retype(self, kind: u64, frames: u64) -> Result<u64, Error> {
        value(abi::RETYPE, [self, kind, frames, 0])
    }
}

/// Makes an object of an [`abi::kind`] and returns its handle.
pub fn make(source: impl Source, kind: u64) -> Result<u64, Error> {
    source.retype(kind, 0)
}

/// Splits off a smaller region of untyped memory.
pub fn make_region(source: impl Source, frames: u64) -> Result<u64, Error> {
    source.retype(abi::kind::UNTYPED, frames)
}

/// Finds a region inside another one. See [`abi::REGION_AT`].
pub fn region_at(outer: u64, offset: u64) -> Result<u64, Error> {
    value(abi::REGION_AT, [outer, offset, 0, 0])
}

/// Destroys everything made from a region. The kernel refuses while any of it is
/// mapped somewhere outside the region.
pub fn reset(region: u64) -> Result<(), Error> {
    simple(abi::RESET, [region, 0, 0])
}

/// Copies a capability within this program's own table.
pub fn copy(handle: u64, rights: u8, badge: u64) -> Result<u64, Error> {
    value(abi::COPY, [handle, rights.into(), badge, abi::OWN_TABLE])
}

/// Copies a capability to another table, and returns the handle there.
pub fn copy_to(table: u64, handle: u64, rights: u8, badge: u64) -> Result<u64, Error> {
    value(abi::COPY, [handle, rights.into(), badge, table])
}

/// Copies a capability for only some of its ports, interrupts or frames of registers.
pub fn narrow(handle: u64, first: u64, last: u64) -> Result<u64, Error> {
    value(abi::NARROW, [handle, first, last, 0])
}

pub fn delete(handle: u64) -> Result<(), Error> {
    simple(abi::DELETE, [handle, 0, 0])
}

/// How the pixels of a screen are laid out. See [`abi::SCREEN`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Screen {
    pub width: u64,
    pub height: u64,
    /// Bytes from one row of pixels to the next.
    pub row: u64,
    /// How many pages of pixels there are.
    pub pages: u64,
}

pub fn screen(handle: u64) -> Result<Screen, Error> {
    // SAFETY: only returns numbers.
    let [width, height, row, pages] = unsafe { syscall(abi::SCREEN, [handle, 0, 0, 0, 0, 0]) }?;
    Ok(Screen {
        width,
        height,
        row,
        pages,
    })
}

/// Maps one page of a screen's pixels.
///
/// # Safety
/// As for [`map`].
pub unsafe fn map_screen(space: u64, screen: u64, address: u64, page: u64) -> Result<(), Error> {
    value(abi::MAP_SCREEN, [space, screen, address, page]).map(|_| ())
}

/// Says how long a file loaded with the kernel is, and what it's called.
pub fn file(handle: u64) -> Result<(u64, [u8; abi::FILE_NAME]), Error> {
    // SAFETY: only returns numbers.
    let [length, a, b, _] = unsafe { syscall(abi::FILE, [handle, 0, 0, 0, 0, 0]) }?;
    let mut name = [0; abi::FILE_NAME];
    for (bytes, word) in name.chunks_mut(8).zip([a, b]) {
        bytes.copy_from_slice(&word.to_le_bytes());
    }
    Ok((length, name))
}

/// Maps one page of such a file.
///
/// # Safety
/// In this program, nothing may already use the address.
pub unsafe fn map_file(space: u64, file: u64, address: u64, page: u64) -> Result<(), Error> {
    value(abi::MAP_FILE, [space, file, address, page]).map(|_| ())
}

/// Maps a frame, in this program or another.
///
/// # Safety
/// In this program, nothing may already use the address, and Rust code must
/// treat the memory as shared if anyone else can write to it.
pub unsafe fn map(space: u64, frame: u64, address: u64, access: u64) -> Result<(), Error> {
    value(abi::MAP, [space, frame, address, access]).map(|_| ())
}

/// # Safety
/// In this program, nothing may use the memory any more.
pub unsafe fn unmap(space: u64, address: u64) -> Result<(), Error> {
    // SAFETY: passed on to the caller.
    unsafe { unmap_pages(space, address, 1) }
}

/// Unmaps several pages, however many. This stops at the first that isn't mapped.
///
/// # Safety
/// As for [`unmap`].
pub unsafe fn unmap_pages(space: u64, address: u64, count: u64) -> Result<(), Error> {
    for done in (0..count).step_by(abi::MOST_PAGES as usize) {
        let part = (count - done).min(abi::MOST_PAGES);
        simple(abi::UNMAP, [space, address + done * abi::FRAME_SIZE, part])?;
    }
    Ok(())
}

/// Changes what programs may do with at most [`abi::MOST_PAGES`] pages. See
/// [`abi::PROTECT`].
///
/// # Safety
/// In this program, nothing may use the pages in a way that they don't allow any more, and
/// code may only run if it was meant to.
pub unsafe fn protect(space: u64, address: u64, count: u64, access: u64) -> Result<(), Error> {
    value(abi::PROTECT, [space, address, count, access]).map(|_| ())
}

/// Maps `count` frames of a region, only to read or execute. See [`abi::MAP_REGION`].
///
/// # Safety
/// In this program, nothing may use the pages yet.
pub unsafe fn map_region(
    space: u64,
    region: u64,
    address: u64,
    first: u64,
    count: u64,
    access: u64,
) -> Result<(), Error> {
    let arguments = [space, region, address, first, count, access];
    // SAFETY: passed on to the caller.
    unsafe { syscall(abi::MAP_REGION, arguments) }.map(|_| ())
}

/// Moves at most [`abi::MOST_PAGES`] pages. See [`abi::MOVE`].
///
/// # Safety
/// In this program, nothing may use the pages at their old addresses any more, and nothing
/// may use the new ones yet.
pub unsafe fn move_pages(
    space: u64,
    from: u64,
    to: u64,
    count: u64,
    access: u64,
) -> Result<(), Error> {
    // SAFETY: passed on to the caller.
    unsafe { syscall(abi::MOVE, [space, from, to, count, access, 0]) }.map(|_| ())
}

pub fn map_table(space: u64, table: u64, address: u64) -> Result<(), Error> {
    simple(abi::MAP_TABLE, [space, table, address])
}

/// Notifies `notification` when a thread ends.
pub fn watch(thread: u64, notification: u64) -> Result<(), Error> {
    simple(abi::WATCH, [thread, notification, 0])
}

/// Turns interrupts into notifications.
pub fn bind(interrupt: u64, notification: u64) -> Result<(), Error> {
    simple(abi::BIND, [interrupt, notification, 0])
}

pub fn acknowledge(interrupt: u64) -> Result<(), Error> {
    simple(abi::ACKNOWLEDGE, [interrupt, 0, 0])
}

pub fn port_read(ports: u64, port: u16) -> Result<u8, Error> {
    value(abi::PORT_READ, [ports, port.into(), 0, 0]).map(|value| value as u8)
}

pub fn port_write(ports: u64, port: u16, value: u8) -> Result<(), Error> {
    simple(abi::PORT_WRITE, [ports, port.into(), value.into()])
}

pub fn port_write_16(ports: u64, port: u16, value: u16) -> Result<(), Error> {
    simple(abi::PORT_WRITE_16, [ports, port.into(), value.into()])
}

pub fn port_read_16(ports: u64, port: u16) -> Result<u16, Error> {
    value(abi::PORT_READ_16, [ports, port.into(), 0, 0]).map(|value| value as u16)
}

pub fn port_read_32(ports: u64, port: u16) -> Result<u32, Error> {
    value(abi::PORT_READ_32, [ports, port.into(), 0, 0]).map(|value| value as u32)
}

pub fn port_write_32(ports: u64, port: u16, value: u32) -> Result<(), Error> {
    simple(abi::PORT_WRITE_32, [ports, port.into(), value.into()])
}

/// Maps one page of device registers. See [`abi::MAP_REGISTERS`].
///
/// # Safety
/// As for [`map`]. The device must not break this program's memory safety.
pub unsafe fn map_registers(
    space: u64,
    registers: u64,
    address: u64,
    frame: u64,
) -> Result<(), Error> {
    value(abi::MAP_REGISTERS, [space, registers, address, frame]).map(|_| ())
}

/// Says where the firmware's tables are. See [`abi::FIRMWARE_TABLES`].
pub fn firmware_tables(registers: u64) -> Result<u64, Error> {
    value(abi::FIRMWARE_TABLES, [registers, 0, 0, 0])
}

/// Maps one page of the firmware's memory. See [`abi::MAP_FIRMWARE`].
///
/// # Safety
/// As for [`map`].
pub unsafe fn map_firmware(
    space: u64,
    registers: u64,
    address: u64,
    frame: u64,
) -> Result<(), Error> {
    value(abi::MAP_FIRMWARE, [space, registers, address, frame]).map(|_| ())
}

/// Says where a frame is in physical memory. See [`abi::FRAME_ADDRESS`].
pub fn frame_address(dma: u64, frame: u64) -> Result<u64, Error> {
    value(abi::FRAME_ADDRESS, [dma, frame, 0, 0])
}

/// Talks to a hypervisor. See [`abi::PORT_EXCHANGE`].
pub fn port_exchange(ports: u64, port: u16, [a, b, c]: [u32; 3]) -> Result<[u32; 4], Error> {
    let arguments = [ports, port.into(), a.into(), b.into(), c.into(), 0];
    // SAFETY: only returns numbers.
    let values = unsafe { syscall(abi::PORT_EXCHANGE, arguments) }?;
    Ok(values.map(|value| value as u32))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    NotStarted,
    Running,
    Exited(u64),
    /// By a CPU exception. The address is only for page faults.
    Killed {
        vector: u64,
        error: u64,
        address: u64,
    },
}

/// How long CPUs have worked for the program that a thread belongs to, in microseconds, or
/// for this one with [`abi::OWN_THREAD`].
pub fn cpu_time(thread: u64) -> Result<u64, Error> {
    value(abi::CPU_TIME, [thread, 0, 0, 0])
}

/// Sets how urgent a thread is, an [`abi::urgency`]. `allowed` is a capability for that, or
/// [`abi::NO_CAPABILITY`] to make it less urgent than before.
pub fn set_urgency(thread: u64, urgency: u64, allowed: u64) -> Result<(), Error> {
    simple(abi::SET_URGENCY, [thread, urgency, allowed])
}

pub fn status(thread: u64) -> Result<Status, Error> {
    // SAFETY: only returns values.
    let [state, code, error, address] = unsafe { syscall(abi::STATUS, [thread, 0, 0, 0, 0, 0]) }?;
    Ok(match state {
        abi::state::NOT_STARTED => Status::NotStarted,
        abi::state::RUNNING => Status::Running,
        abi::state::EXITED => Status::Exited(code),
        _ => Status::Killed {
            vector: code,
            error,
            address,
        },
    })
}
