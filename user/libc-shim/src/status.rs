//! `stat` and `access`: what there is to know about a file.

use crate::{
    descriptors::{Open, What, fail, get, path},
    files::{self, Failure, Kind},
    service,
};
use abi::rights;
use core::ffi::c_char;
use rt::files::Status;

/// `struct stat`, as on Linux.
#[repr(C)]
pub struct Stat {
    device: u64,
    number: u64,
    links: u64,
    mode: u32,
    user: u32,
    group: u32,
    padding: u32,
    special_device: u64,
    size: i64,
    block_size: i64,
    blocks: i64,
    /// When it was used, changed, and changed in any way.
    times: [i64; 6],
    unused: [i64; 3],
}

const _: () = assert!(size_of::<Stat>() == 144);

const DIRECTORY: u32 = 0o040_000;
const CHARACTERS: u32 = 0o020_000;
const FILE: u32 = 0o100_000;
const SOCKET: u32 = 0o140_000;

fn stat_of(open: &Open) -> Result<Stat, Failure> {
    let (mode, size) = match &open.what {
        What::File(file) => return Ok(stat_of_own(file.0)),
        What::Directory => return Ok(stat_of_directory()),
        What::Served(file) => {
            return service::with(|files| files.status(file.0, b"")).map(stat_of_status);
        }
        What::Input | What::Output => (CHARACTERS, 0),
        What::Socket(_) => (SOCKET, 0),
        What::Memory(memory) => (FILE, memory.size() as u64),
        // On Linux, those have no kind.
        What::Counter(_) | What::Timer(_) | What::Poller(_) | What::Signals => (0, 0),
    };
    // No two that are open at the same time have the same number.
    let number = &raw const *open as u64;
    Ok(new_stat(mode | 0o600, number, size, 0))
}

/// Numbers from the service count from 1, so these are different.
const OWN: u64 = 1 << 32;

fn stat_of_directory() -> Stat {
    new_stat(DIRECTORY | 0o555, OWN, 0, 0)
}

fn stat_of_own(file: usize) -> Stat {
    let writable = if files::can_change(file) { 0o200 } else { 0 };
    let size = files::length(file) as u64;
    new_stat(FILE | 0o444 | writable, OWN + 1 + file as u64, size, 0)
}

/// The mode has what this program may do, not what others may.
fn stat_of_status(status: Status) -> Stat {
    let mode = if status.is_directory {
        DIRECTORY | 0o111
    } else {
        FILE
    };
    let allows = |right, bits| if status.rights & right != 0 { bits } else { 0 };
    let mode = mode | allows(rights::READ, 0o444) | allows(rights::WRITE, 0o200);
    new_stat(mode, status.number, status.size, status.modified)
}

fn new_stat(mode: u32, number: u64, size: u64, modified: u64) -> Stat {
    let size = size as i64;
    let seconds = (modified / 1000) as i64;
    let nanoseconds = (modified % 1000 * 1_000_000) as i64;
    Stat {
        device: 1,
        number,
        links: 1,
        mode,
        user: 0,
        group: 0,
        padding: 0,
        special_device: 0,
        size,
        block_size: 4096,
        blocks: (size + 511) / 512,
        times: [
            seconds,
            nanoseconds,
            seconds,
            nanoseconds,
            seconds,
            nanoseconds,
        ],
        unused: [0; 3],
    }
}

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn fstat(number: i32, result: *mut Stat) -> i32 {
    match get(number).and_then(|open| stat_of(&open)) {
        Ok(about) => {
            // SAFETY: the caller guarantees it.
            unsafe { result.write(about) };
            0
        }
        Err(why) => fail(why),
    }
}

fn stat_path(path: &[u8]) -> Result<Stat, Failure> {
    match files::find(path)? {
        Some(Kind::File(file)) => Ok(stat_of_own(file)),
        Some(Kind::Directory) => Ok(stat_of_directory()),
        Some(Kind::Served(at, rest)) => {
            service::with(|files| files.status(at, rest.get())).map(stat_of_status)
        }
        None => Err(Failure::NotFound),
    }
}

/// # Safety
/// `name` must be a C string, and `result` valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn stat(name: *const c_char, result: *mut Stat) -> i32 {
    // SAFETY: the caller guarantees it.
    match stat_path(unsafe { path(name) }) {
        Ok(about) => {
            // SAFETY: as above.
            unsafe { result.write(about) };
            0
        }
        Err(why) => fail(why),
    }
}

/// There are no links.
///
/// # Safety
/// As for [`stat`].
#[unsafe(no_mangle)]
unsafe extern "C" fn lstat(name: *const c_char, result: *mut Stat) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { stat(name, result) }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn access(name: *const c_char, mode: i32) -> i32 {
    // SAFETY: the caller guarantees it.
    match stat_path(unsafe { path(name) }) {
        // Both have the same three bits.
        Ok(about) if mode as u32 & !(about.mode >> 6) & 7 != 0 => fail(Failure::NotAllowed),
        Ok(_) => 0,
        Err(why) => fail(why),
    }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn eaccess(name: *const c_char, mode: i32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { access(name, mode) }
}
