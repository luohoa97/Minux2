//! What programs ask about the computer and who uses it: limits, names and settings.
//!
//! A program works for one user, and can't become another. That name gives no rights: programs may
//! do what their capabilities let them do.

use crate::{
    Local,
    descriptors::{self, fail, name_at},
    events::select,
    files::{self, Failure, Kind, Name},
    heap,
    lock::hold,
    posix::{EINVAL, ENOSYS, Time, set_errno, strerror},
    processes, service,
    status::status_of,
    threads,
};
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::{null, null_mut},
};
use rt::{accounts::FIRST_NUMBER, object::cpu_time, random};

const EPERM: i32 = 1;
const ENOTTY: i32 = 25;
const ERANGE: i32 = 34;

const HOST: &CStr = c"minux";

/// What programs see as the number of the user and of the user's group. Init says it when it
/// starts the user's programs. Like the name, it gives no rights, and nothing here decides by it.
pub fn user_number() -> u32 {
    // SAFETY: the name is a C string.
    let number = unsafe { crate::posix::getenv(c"USER_ID".as_ptr()) };
    if number.is_null() {
        return FIRST_NUMBER;
    }
    // SAFETY: so is the value.
    let number = unsafe { CStr::from_ptr(number) }.to_str().ok();
    let number = number.and_then(|number| number.parse().ok());
    number.unwrap_or(FIRST_NUMBER)
}

#[unsafe(no_mangle)]
extern "C" fn getuid() -> u32 {
    user_number()
}

#[unsafe(no_mangle)]
extern "C" fn geteuid() -> u32 {
    user_number()
}

#[unsafe(no_mangle)]
extern "C" fn getgid() -> u32 {
    user_number()
}

#[unsafe(no_mangle)]
extern "C" fn getegid() -> u32 {
    user_number()
}

/// What the user is called. Init says that when it starts the user's programs, and they pass
/// it on. It's only a name, and gives no rights.
fn user_name() -> &'static CStr {
    // SAFETY: the name is a C string.
    let name = unsafe { crate::posix::getenv(c"USER".as_ptr()) };
    match name.is_null() {
        true => c"user",
        // SAFETY: so is the value. Callers use it right away, as with any variable.
        false => unsafe { CStr::from_ptr(name) },
    }
}

/// Only works for the one that it already is.
fn become_user(number: u32) -> i32 {
    match number == user_number() {
        true => 0,
        false => set_errno(EPERM),
    }
}

macro_rules! become_functions {
    ($($name:ident)*) => { $(
        #[unsafe(no_mangle)]
        extern "C" fn $name(number: u32) -> i32 {
            become_user(number)
        }
    )* };
}

become_functions!(setuid seteuid setgid setegid);

#[unsafe(no_mangle)]
extern "C" fn setgroups(_count: usize, _groups: *const u32) -> i32 {
    set_errno(EPERM)
}

#[unsafe(no_mangle)]
extern "C" fn chroot(_path: *const c_char) -> i32 {
    set_errno(EPERM)
}

/// `struct passwd`.
#[repr(C)]
struct User {
    name: *const c_char,
    password: *const c_char,
    user: u32,
    group: u32,
    about: *const c_char,
    home: *const c_char,
    shell: *const c_char,
}

fn the_user() -> User {
    // SAFETY: it's a C string.
    let home = unsafe { crate::posix::getenv(c"HOME".as_ptr()) };
    User {
        name: user_name().as_ptr(),
        password: c"".as_ptr(),
        user: user_number(),
        group: user_number(),
        about: c"".as_ptr(),
        home: if home.is_null() { c"/".as_ptr() } else { home },
        shell: c"/usr/bin/fish".as_ptr(),
    }
}

/// Fills in the user, if it's that one. The texts don't need the caller's room.
///
/// # Safety
/// Both must be valid for a write.
unsafe fn give_user(is_it: bool, to: *mut User, result: *mut *mut User) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe {
        if is_it {
            to.write(the_user());
        }
        result.write(if is_it { to } else { null_mut() });
    }
    0
}

/// # Safety
/// `to` and `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn getpwuid_r(
    number: u32,
    to: *mut User,
    _room: *mut c_char,
    _size: usize,
    result: *mut *mut User,
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { give_user(number == user_number(), to, result) }
}

/// # Safety
/// As for [`getpwuid_r`], and `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn getpwnam_r(
    name: *const c_char,
    to: *mut User,
    _room: *mut c_char,
    _size: usize,
    result: *mut *mut User,
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { give_user(CStr::from_ptr(name) == user_name(), to, result) }
}

/// For those that want it to stay, until the next call.
fn keep_user(is_it: bool) -> *const User {
    static LAST: Local<User> = Local::new(User {
        name: null(),
        password: null(),
        user: 0,
        group: 0,
        about: null(),
        home: null(),
        shell: null(),
    });
    if !is_it {
        return null();
    }
    LAST.with(|last| {
        *last = the_user();
        &raw const *last
    })
}

#[unsafe(no_mangle)]
extern "C" fn getpwuid(number: u32) -> *const User {
    keep_user(number == user_number())
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn getpwnam(name: *const c_char) -> *const User {
    // SAFETY: the caller guarantees it.
    keep_user(unsafe { CStr::from_ptr(name) } == user_name())
}

/// `struct group`.
#[derive(Clone, Copy)]
#[repr(C)]
struct Group {
    name: *const c_char,
    password: *const c_char,
    number: u32,
    members: *const *const c_char,
}

/// The user's own, with the same name and number.
fn the_group() -> Group {
    static NOBODY: usize = 0;
    Group {
        name: user_name().as_ptr(),
        password: c"".as_ptr(),
        number: user_number(),
        members: (&raw const NOBODY).cast(),
    }
}

/// # Safety
/// Both must be valid for a write.
unsafe fn give_group(is_it: bool, to: *mut Group, result: *mut *mut Group) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe {
        if is_it {
            to.write(the_group());
        }
        result.write(if is_it { to } else { null_mut() });
    }
    0
}

/// # Safety
/// `to` and `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn getgrgid_r(
    number: u32,
    to: *mut Group,
    _room: *mut c_char,
    _size: usize,
    result: *mut *mut Group,
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { give_group(number == user_number(), to, result) }
}

/// # Safety
/// As for [`getgrgid_r`], and `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn getgrnam_r(
    name: *const c_char,
    to: *mut Group,
    _room: *mut c_char,
    _size: usize,
    result: *mut *mut Group,
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { give_group(CStr::from_ptr(name) == user_name(), to, result) }
}

#[unsafe(no_mangle)]
extern "C" fn getgrgid(number: u32) -> *const Group {
    static LAST: Local<Option<Group>> = Local::new(None);
    if number != user_number() {
        return null();
    }
    LAST.with(|last| &raw const *last.insert(the_group()))
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn getgrnam(name: *const c_char) -> *const Group {
    // SAFETY: the caller guarantees it.
    getgrgid(if unsafe { CStr::from_ptr(name) } == user_name() {
        user_number()
    } else {
        0
    })
}

/// The list of users is empty, for programs that want all of them.
#[unsafe(no_mangle)]
extern "C" fn getpwent() -> *const c_void {
    null()
}

#[unsafe(no_mangle)]
extern "C" fn setpwent() {}

#[unsafe(no_mangle)]
extern "C" fn endpwent() {}

/// The list of groups is empty too.
#[unsafe(no_mangle)]
extern "C" fn getgrent() -> *const c_void {
    null()
}

#[unsafe(no_mangle)]
extern "C" fn setgrent() {}

#[unsafe(no_mangle)]
extern "C" fn endgrent() {}

/// Copies a text with its end. Returns whether there is room.
///
/// # Safety
/// `to` must have room for `size` bytes.
unsafe fn copy(text: &CStr, to: *mut c_char, size: usize) -> bool {
    let text = text.to_bytes_with_nul();
    if text.len() > size {
        return false;
    }
    // SAFETY: there is room.
    unsafe { to.copy_from_nonoverlapping(text.as_ptr().cast(), text.len()) };
    true
}

/// # Safety
/// `to` must have room for `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn gethostname(to: *mut c_char, size: usize) -> i32 {
    // SAFETY: the caller guarantees it.
    match unsafe { copy(HOST, to, size) } {
        true => 0,
        false => fail(Failure::NameTooLong),
    }
}

/// # Safety
/// `to` must have room for `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn __xpg_strerror_r(error: i32, to: *mut c_char, size: usize) -> i32 {
    // SAFETY: the text is one, and the caller guarantees the rest.
    match unsafe { copy(CStr::from_ptr(strerror(error)), to, size) } {
        true => 0,
        false => ERANGE,
    }
}

const TERMINAL: &CStr = c"/dev/tty";

fn name_of_terminal(number: i32) -> Option<&'static CStr> {
    if crate::descriptors::is_terminal_number(number) {
        return Some(TERMINAL);
    }
    crate::pty::name_of(&*crate::descriptors::get(number).ok()?)
}

/// # Safety
/// `to` must have room for `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn ttyname_r(number: i32, to: *mut c_char, size: usize) -> i32 {
    let _lock = crate::lock::hold();
    let Some(name) = name_of_terminal(number) else {
        return ENOTTY;
    };
    // SAFETY: the caller guarantees it.
    match unsafe { copy(name, to, size) } {
        true => 0,
        false => ERANGE,
    }
}

#[unsafe(no_mangle)]
extern "C" fn ttyname(number: i32) -> *const c_char {
    match name_of_terminal(number) {
        Some(name) => name.as_ptr(),
        None => {
            set_errno(ENOTTY);
            core::ptr::null()
        }
    }
}

/// # Safety
/// `to` must be null or have room for 20 bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn ctermid(to: *mut c_char) -> *const c_char {
    if to.is_null() {
        return TERMINAL.as_ptr();
    }
    // SAFETY: the caller guarantees it.
    unsafe { copy(TERMINAL, to, 20) };
    to
}

/// Knows only where the programs are.
///
/// # Safety
/// `to` must have room for `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn confstr(name: i32, to: *mut c_char, size: usize) -> usize {
    const PATH: &CStr = c"/usr/bin";
    if name != 0 {
        set_errno(EINVAL);
        return 0;
    }
    // SAFETY: the caller guarantees it.
    unsafe { copy(PATH, to, size) };
    PATH.count_bytes() + 1
}

#[unsafe(no_mangle)]
extern "C" fn sysconf(name: i32) -> i64 {
    match name {
        // _SC_ARG_MAX: a start page, see `processes`.
        0 => 4096,
        // _SC_CLK_TCK
        2 => 100,
        // _SC_OPEN_MAX
        4 => descriptors::limit() as i64,
        // _SC_PAGESIZE
        30 => abi::FRAME_SIZE as i64,
        // _SC_GETPW_R_SIZE_MAX
        70 => 64,
        // _SC_NPROCESSORS_CONF, _SC_NPROCESSORS_ONLN
        83 | 84 => rt::cpus() as i64,
        // _SC_PHYS_PAGES: what this program could have at most.
        85 => heap::most_pages() as i64,
        // _SC_AVPHYS_PAGES
        86 => match heap::pool().map(|pool| pool.usage()) {
            Some(Ok(usage)) => usage.available as i64,
            _ => set_errno(EINVAL).into(),
        },
        _ => set_errno(EINVAL).into(),
    }
}

const UNLIMITED: u64 = u64::MAX;

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn getrlimit(what: i32, result: *mut [u64; 2]) -> i32 {
    let limit = match what {
        // RLIMIT_STACK
        3 => threads::main_stack() as u64,
        // RLIMIT_CORE
        4 => 0,
        // RLIMIT_NOFILE
        7 => {
            let limits = [descriptors::limit(), descriptors::MOST_DESCRIPTORS];
            // SAFETY: the caller guarantees it.
            unsafe { result.write(limits.map(|limit| limit as u64)) };
            return 0;
        }
        0..16 => UNLIMITED,
        _ => return set_errno(EINVAL),
    };
    // SAFETY: the caller guarantees it.
    unsafe { result.write([limit; 2]) };
    0
}

/// Only how many files can be open is up to the program. Memory is what else limits it, and
/// that is up to whoever starts it.
///
/// # Safety
/// `limits` must be valid for a read.
#[unsafe(no_mangle)]
unsafe extern "C" fn setrlimit(what: i32, limits: *const [u64; 2]) -> i32 {
    // SAFETY: the caller guarantees it.
    let [now, most] = unsafe { limits.read() };
    match what {
        // RLIMIT_NOFILE
        7 if now > most => set_errno(EINVAL),
        7 if descriptors::set_limit(now) => 0,
        _ => set_errno(EPERM),
    }
}

/// `struct rusage`, which starts with two times in seconds and microseconds.
pub type Usage = [u64; 34];

/// Only says how long CPUs worked for a program. The kernel doesn't tell its own part of
/// that apart, so all of it counts as the program's.
pub fn usage(microseconds: u64) -> Usage {
    let mut usage = [0; 34];
    usage[0] = microseconds / 1_000_000;
    usage[1] = microseconds % 1_000_000;
    usage
}

/// How long CPUs have worked for this program, in microseconds.
pub fn own_cpu_time() -> u64 {
    cpu_time(abi::OWN_THREAD).unwrap_or(0)
}

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn getrusage(who: i32, result: *mut Usage) -> i32 {
    let time = match who {
        // RUSAGE_CHILDREN
        -1 => processes::children_cpu_time(),
        // RUSAGE_SELF. The kernel only knows the sum of all threads, so RUSAGE_THREAD
        // gets that, too.
        0 | 1 => own_cpu_time(),
        _ => return set_errno(EINVAL),
    };
    // SAFETY: the caller guarantees it.
    unsafe { result.write(usage(time)) };
    0
}

/// In microseconds, because `CLOCKS_PER_SEC` is a million.
#[unsafe(no_mangle)]
extern "C" fn clock() -> i64 {
    own_cpu_time() as i64
}

/// All times are in hundredths of a second, as `sysconf` says.
///
/// # Safety
/// `result` must be null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn times(result: *mut [i64; 4]) -> i64 {
    let [own, children] =
        [own_cpu_time(), processes::children_cpu_time()].map(|time| (time / 10_000) as i64);
    if !result.is_null() {
        // SAFETY: the caller guarantees it.
        unsafe { result.write([own, 0, children, 0]) };
    }
    (rt::clock() / 10) as i64
}

/// # Safety
/// `to` must have room for `size` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn getrandom(to: *mut u8, size: usize, _flags: u32) -> isize {
    // As on Linux, programs can count on getting all of it.
    let mut bytes = [0; 256];
    let mut done = 0;
    while done < size {
        let part = &mut bytes[..(size - done).min(256)];
        if random::fill(part).is_err() {
            return set_errno(ENOSYS) as isize;
        }
        // SAFETY: the caller guarantees it.
        unsafe {
            to.add(done)
                .copy_from_nonoverlapping(part.as_ptr(), part.len())
        };
        done += part.len();
    }
    size as isize
}

/// Nobody can watch files yet.
#[unsafe(no_mangle)]
extern "C" fn inotify_init1(_flags: i32) -> i32 {
    set_errno(ENOSYS)
}

#[unsafe(no_mangle)]
extern "C" fn inotify_add_watch(_number: i32, _path: *const c_char, _what: u32) -> i32 {
    set_errno(ENOSYS)
}

#[unsafe(no_mangle)]
extern "C" fn inotify_init() -> i32 {
    set_errno(ENOSYS)
}

#[unsafe(no_mangle)]
extern "C" fn inotify_rm_watch(_number: i32, _watch: i32) -> i32 {
    set_errno(ENOSYS)
}

/// Programs have no parts that load later.
#[unsafe(no_mangle)]
extern "C" fn dl_iterate_phdr(_f: *const c_void, _argument: *mut c_void) -> i32 {
    0
}

/// Doesn't know the names of functions.
#[unsafe(no_mangle)]
extern "C" fn dladdr(_address: *const c_void, _result: *mut c_void) -> i32 {
    0
}

/// Writes a `struct statfs` with how much is free on the disk that has a file. Fails if nobody
/// knows, because programs take a 0 for a full disk and don't even try to write.
///
/// # Safety
/// `result` must be valid for a write.
unsafe fn write_room(name: &Name, result: *mut [u64; 15]) -> i32 {
    const EXT: u64 = 0xef53;
    let room = match files::find(name) {
        Ok(Some(Kind::Served(at, _))) => service::with(|files| files.room(at)),
        Ok(Some(_)) => return set_errno(ENOSYS),
        Ok(None) => Err(Failure::NotFound),
        Err(why) => Err(why),
    };
    let [blocks, free, files, free_files] = match room {
        Ok([0, ..]) => return set_errno(ENOSYS),
        Ok(room) => room,
        Err(why) => return fail(why),
    };
    let mut all = [0; 15];
    all[..7].copy_from_slice(&[EXT, abi::FRAME_SIZE, blocks, free, free, files, free_files]);
    // The longest name, and the size of a block again.
    (all[8], all[9]) = (255, abi::FRAME_SIZE);
    // SAFETY: the caller guarantees it.
    unsafe { result.write(all) };
    0
}

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn fstatfs(file: i32, result: *mut [u64; 15]) -> i32 {
    let _lock = hold();
    let name = match crate::descriptors::get(file) {
        Ok(open) => open.name,
        Err(why) => return fail(why),
    };
    match name {
        // SAFETY: the caller guarantees it.
        Some(name) => unsafe { write_room(&name, result) },
        None => set_errno(ENOSYS),
    }
}

///
/// # Safety
/// `path` must be a C string, and `result` valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn statfs(path: *const c_char, result: *mut [u64; 15]) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(crate::descriptors::AT_FDCWD, path) };
    match name.and_then(|name| status_of(&name).map(|_| name)) {
        // SAFETY: as above.
        Ok(name) => unsafe { write_room(&name, result) },
        Err(why) => fail(why),
    }
}

/// # Safety
/// `time` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn clock_nanosleep(
    clock: i32,
    flags: i32,
    time: *const Time,
    _left: *mut Time,
) -> i32 {
    const TIMER_ABSTIME: i32 = 1;
    // SAFETY: the caller guarantees it.
    let Some(mut time) = (unsafe { (*time).milliseconds() }) else {
        return EINVAL;
    };
    if flags & TIMER_ABSTIME != 0 {
        if crate::posix::has_date(clock) {
            time = threads::since_boot(time);
        }
        time = time.saturating_sub(rt::clock());
    }
    rt::sleep(time);
    0
}

/// # Safety
/// The sets must be null or valid, and so must `limit`.
#[unsafe(no_mangle)]
unsafe extern "C" fn pselect(
    count: i32,
    reads: *mut u64,
    writes: *mut u64,
    errors: *mut u64,
    limit: *const Time,
    _mask: *const u64,
) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let limit = match unsafe { limit.as_ref() }.map(Time::milliseconds) {
        None => None,
        Some(Some(limit)) => Some(limit),
        Some(None) => return set_errno(EINVAL),
    };
    // SAFETY: as above.
    unsafe { select(count, [reads, writes, errors], limit) }
}

/// # Safety
/// As for [`pselect`]. The limit is in seconds and microseconds.
#[unsafe(export_name = "select")]
unsafe extern "C" fn select_until(
    count: i32,
    reads: *mut u64,
    writes: *mut u64,
    errors: *mut u64,
    limit: *const [i64; 2],
) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let limit = match unsafe { limit.as_ref() } {
        None => None,
        Some([seconds, rest]) if *seconds >= 0 && *rest >= 0 => {
            let seconds = (*seconds as u64).saturating_mul(1000);
            Some(seconds.saturating_add((*rest as u64).div_ceil(1000)))
        }
        Some(_) => return set_errno(EINVAL),
    };
    // SAFETY: as above.
    unsafe { select(count, [reads, writes, errors], limit) }
}

/// Signals don't end it, because no function here stops for them.
#[unsafe(no_mangle)]
extern "C" fn pause() -> i32 {
    let _lock = hold();
    // SAFETY: there are no sets.
    unsafe { select(0, [core::ptr::null_mut(); 3], None) }
}
