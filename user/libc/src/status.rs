//! `stat` and `access`: what there is to know about a file.

use crate::{
    descriptors::{AT_FDCWD, Open, What, close, fail, get, name_at, open_path, special},
    files::{self, Failure, Kind, Name},
    gpu,
    lock::hold,
    posix::Time,
    proc, processes, service,
    system::user_number,
};
use abi::rights;
use core::{
    ffi::{c_char, c_void},
    ptr::null,
};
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
const PIPE: u32 = 0o010_000;
const SOCKET: u32 = 0o140_000;

impl Stat {
    pub fn is_directory(&self) -> bool {
        self.mode & 0o170_000 == DIRECTORY
    }
}

fn stat_of(open: &Open) -> Result<Stat, Failure> {
    let (mode, size) = match &open.what {
        What::File(file) => return Ok(stat_of_own(file.0)),
        What::Directory => return Ok(stat_of_directory(&open.name.unwrap_or(Name::TOP))),
        What::Served(file) => {
            let status = service::with(|files| files.status(file.0, b""))?;
            return Ok(stat_of_status(status, &open.name.unwrap_or(Name::TOP)));
        }
        What::Terminal => return Ok(stat_of_terminal()),
        What::Null | What::Random | What::Master(_) | What::Shell(_) => (CHARACTERS, 0),
        What::Pipe(_) => (PIPE, 0),
        What::Socket(_) | What::Program(_) | What::Listener | What::Stream(_) | What::Client(_) => {
            (SOCKET, 0)
        }
        What::Memory(memory) => (FILE, memory.size() as u64),
        What::Report(_) => return Ok(stat_of_report()),
        What::Card(_) => return Ok(stat_of_card()),
        What::Picture(picture) => (FILE, picture.size()),
        // On Linux, those have no kind.
        What::Counter(_) | What::Timer(_) | What::Poller(_) | What::Signals | What::Process(_) => {
            (0, 0)
        }
    };
    // No two that are open at the same time have the same number.
    let number = &raw const *open as u64;
    Ok(new_stat(mode | 0o600, number, size, 0))
}

/// Numbers from the service count from 1, so these are different.
const OWN: u64 = 1 << 32;

/// A directory in memory is nothing but a name, so its number comes from that. Programs
/// that go through directories look out for one that they have seen.
fn stat_of_directory(name: &Name) -> Stat {
    // FNV-1a.
    let hash = name.get().iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3)
    });
    let writable = if files::keeps_new(name) { 0o200 } else { 0 };
    new_stat(DIRECTORY | 0o555 | writable, (2 * OWN) | hash, 0, 0)
}

fn stat_of_card() -> Stat {
    let status = new_stat(CHARACTERS | 0o666, OWN - 2, 0, 0);
    Stat {
        special_device: gpu::DEVICE,
        ..status
    }
}

/// Its device number is how `ps` finds the terminal of a program.
fn stat_of_terminal() -> Stat {
    let status = new_stat(CHARACTERS | 0o666, OWN - 1, 0, 0);
    Stat {
        special_device: proc::TERMINAL,
        ..status
    }
}

/// As on Linux, these don't say how long they are.
fn stat_of_report() -> Stat {
    new_stat(FILE | 0o444, OWN - 3, 0, 0)
}

fn stat_of_own(file: usize) -> Stat {
    let writable = if files::can_change(file) { 0o200 } else { 0 };
    let size = files::length(file) as u64;
    new_stat(FILE | 0o444 | writable, OWN + 1 + file as u64, size, 0)
}

/// The mode is what `chmod` left there. It says nothing about what a program may do.
fn stat_of_status(status: Status, name: &Name) -> Stat {
    let kind = match status.is_directory {
        true => DIRECTORY,
        // `/usr` keeps no modes, and that's what programs there have elsewhere.
        false if processes::is_installed(name) => FILE | 0o111,
        false => FILE,
    };
    new_stat(
        kind | u32::from(status.mode),
        status.number,
        status.size,
        status.modified,
    )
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
        user: user_number(),
        group: user_number(),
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
    let _lock = hold();
    match get(number).and_then(|open| stat_of(&open)) {
        Ok(about) => {
            // SAFETY: the caller guarantees it.
            unsafe { result.write(about) };
            0
        }
        Err(why) => fail(why),
    }
}

pub fn status_of(name: &Name) -> Result<Stat, Failure> {
    if gpu::is_card(name) {
        return Ok(stat_of_card());
    }
    match special(name) {
        Some(What::Terminal) => return Ok(stat_of_terminal()),
        Some(What::Report(_)) => return Ok(stat_of_report()),
        _ => {}
    }
    if special(name).is_some() {
        return Ok(new_stat(CHARACTERS | 0o666, OWN - 1, 0, 0));
    }
    match files::find(name)? {
        Some(Kind::File(file)) => Ok(stat_of_own(file)),
        Some(Kind::Directory) => Ok(stat_of_directory(name)),
        Some(Kind::Served(at, rest)) => {
            let status = service::with(|files| files.status(at, rest.get()))?;
            Ok(stat_of_status(status, name))
        }
        None => Err(Failure::NotFound),
    }
}

/// What this program may do with a file, as `R_OK`, `W_OK` and `X_OK`. That depends on
/// its capabilities, and never on the mode. Any file that it can read can be started,
/// because that gives the new program nothing.
fn allowed(name: &Name) -> Result<i32, Failure> {
    const R_OK: i32 = 4;
    const W_OK: i32 = 2;
    const X_OK: i32 = 1;
    if matches!(special(name), Some(What::Report(_))) {
        return Ok(R_OK);
    }
    if special(name).is_some() || gpu::is_card(name) {
        return Ok(R_OK | W_OK);
    }
    let write = |may| if may { W_OK } else { 0 };
    match files::find(name)? {
        // Only the file service has files that can be started.
        Some(Kind::File(file)) => Ok(R_OK | write(files::can_change(file))),
        Some(Kind::Directory) => Ok(R_OK | X_OK | write(files::keeps_new(name))),
        Some(Kind::Served(at, rest)) => {
            let status = service::with(|files| files.status(at, rest.get()))?;
            let read = match status.rights & rights::READ {
                0 => 0,
                _ => R_OK | X_OK,
            };
            Ok(read | write(status.rights & rights::WRITE != 0))
        }
        None => Err(Failure::NotFound),
    }
}

/// With an empty path and the flag for it, that's what is open itself. There are no
/// links, so nothing changes if they shouldn't be followed.
///
/// # Safety
/// `name` must be a C string, and `result` valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn fstatat(
    directory: i32,
    name: *const c_char,
    result: *mut Stat,
    flags: i32,
) -> i32 {
    let _lock = hold();
    const AT_EMPTY_PATH: i32 = 0x1000;
    // SAFETY: the caller guarantees it.
    unsafe {
        if flags & AT_EMPTY_PATH != 0 && name.read() == 0 {
            return fstat(directory, result);
        }
        match name_at(directory, name).and_then(|name| status_of(&name)) {
            Ok(about) => {
                result.write(about);
                0
            }
            Err(why) => fail(why),
        }
    }
}

/// # Safety
/// As for [`fstatat`].
#[unsafe(no_mangle)]
unsafe extern "C" fn stat(name: *const c_char, result: *mut Stat) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { fstatat(AT_FDCWD, name, result, 0) }
}

/// # Safety
/// As for [`fstatat`].
#[unsafe(no_mangle)]
unsafe extern "C" fn lstat(name: *const c_char, result: *mut Stat) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { fstatat(AT_FDCWD, name, result, 0) }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn faccessat(directory: i32, name: *const c_char, mode: i32, _flags: i32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(directory, name) };
    match name.and_then(|name| allowed(&name)) {
        Ok(allowed) if mode & !allowed != 0 => fail(Failure::NotAllowed),
        Ok(_) => 0,
        Err(why) => fail(why),
    }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn access(name: *const c_char, mode: i32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { faccessat(AT_FDCWD, name, mode, 0) }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn eaccess(name: *const c_char, mode: i32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { faccessat(AT_FDCWD, name, mode, 0) }
}

// Times. A file knows when it changed last, and nothing else.

/// Whether these times, for when a file was used and changed, ask for a change to the
/// present. No other change is possible.
///
/// # Safety
/// `times` must be null or point to two.
unsafe fn asks_for_now(times: *const Time) -> Result<bool, Failure> {
    const UTIME_NOW: i64 = 0x3fff_ffff;
    const UTIME_OMIT: i64 = 0x3fff_fffe;
    if times.is_null() {
        return Ok(true);
    }
    // SAFETY: the caller guarantees it.
    match unsafe { &*times.add(1) }.nanoseconds {
        UTIME_NOW => Ok(true),
        UTIME_OMIT => Ok(false),
        _ => Err(Failure::NotSupported),
    }
}

/// # Safety
/// `times` must be null or point to two.
#[unsafe(no_mangle)]
unsafe extern "C" fn futimens(number: i32, times: *const Time) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let result = unsafe { asks_for_now(times) }.and_then(|is_now| {
        let open = get(number)?;
        match &open.what {
            _ if !is_now => Ok(()),
            // Those have no times.
            What::File(_) => Ok(()),
            // A change that changes nothing else.
            What::Served(file) => service::with(|files| {
                let size = files.status(file.0, b"")?.size;
                files.resize(file.0, size)
            }),
            _ => Err(Failure::NotSupported),
        }
    });
    result.map_or_else(fail, |()| 0)
}

/// # Safety
/// `name` must be a C string, and `times` null or point to two.
#[unsafe(no_mangle)]
unsafe extern "C" fn utimensat(
    directory: i32,
    name: *const c_char,
    times: *const Time,
    _flags: i32,
) -> i32 {
    let _lock = hold();
    const O_WRONLY: i32 = 1;
    // SAFETY: the caller guarantees it.
    unsafe {
        let open = name_at(directory, name).and_then(|name| open_path(name, O_WRONLY));
        match open {
            Ok(number) => {
                let result = futimens(number, times);
                close(number);
                result
            }
            Err(why) => fail(why),
        }
    }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn utimes(name: *const c_char, times: *const c_void) -> i32 {
    if !times.is_null() {
        return fail(Failure::NotSupported);
    }
    // SAFETY: the caller guarantees it.
    unsafe { utimensat(AT_FDCWD, name, null(), 0) }
}

#[unsafe(no_mangle)]
extern "C" fn futimes(number: i32, times: *const c_void) -> i32 {
    if !times.is_null() {
        return fail(Failure::NotSupported);
    }
    // SAFETY: null is fine.
    unsafe { futimens(number, null()) }
}

/// # Safety
/// `name` must be a C string, and `times` null or two times in seconds.
#[unsafe(no_mangle)]
unsafe extern "C" fn utime(name: *const c_char, times: *const [i64; 2]) -> i32 {
    // SAFETY: the caller guarantees it.
    let times = unsafe { times.as_ref() }.map(|times| {
        times.map(|seconds| Time {
            seconds,
            nanoseconds: 0,
        })
    });
    let times = times.as_ref().map_or(null(), |times| times.as_ptr());
    // SAFETY: as above, and that's two times or null.
    unsafe { utimensat(AT_FDCWD, name, times, 0) }
}

// Owners and permissions. What a program may do depends on its capabilities, so files
// have no owners. They keep a mode, only for programs that expect one.

#[unsafe(no_mangle)]
extern "C" fn umask(_mode: u32) -> u32 {
    let _lock = hold();
    0
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn chmod(name: *const c_char, mode: u32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { fchmodat(AT_FDCWD, name, mode, 0) }
}

#[unsafe(no_mangle)]
extern "C" fn fchmod(number: i32, mode: u32) -> i32 {
    let _lock = hold();
    let result = get(number).and_then(|open| match &open.what {
        What::Served(file) => service::with(|files| files.set_mode(file.0, b"", mode as u16)),
        // Nobody can open it a second time once its name is gone.
        What::Memory(_) => Ok(()),
        _ => Err(Failure::NotPermitted),
    });
    result.map_or_else(fail, |()| 0)
}

/// There are no links, so the flag about them changes nothing.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn fchmodat(directory: i32, name: *const c_char, mode: u32, _flags: i32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(directory, name) };
    let result = name.and_then(|name| match files::find(&name)? {
        Some(Kind::Served(at, rest)) => {
            service::with(|files| files.set_mode(at, rest.get(), mode as u16))
        }
        // Those are only in this program's memory.
        Some(_) => Err(Failure::NotPermitted),
        None => Err(Failure::NotFound),
    });
    result.map_or_else(fail, |()| 0)
}

#[unsafe(no_mangle)]
extern "C" fn fchown(_number: i32, _user: u32, _group: u32) -> i32 {
    let _lock = hold();
    fail(Failure::NotPermitted)
}

#[unsafe(no_mangle)]
extern "C" fn fchownat(
    _directory: i32,
    _name: *const c_char,
    _user: u32,
    _group: u32,
    _flags: i32,
) -> i32 {
    let _lock = hold();
    fail(Failure::NotPermitted)
}
