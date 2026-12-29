//! Everything that isn't memory. Most of these answer that something doesn't
//! exist.

use crate::{Local, Output};
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::{null, null_mut},
};
use rt::{clock, sleep, yield_now};

const ENOENT: i32 = 2;
pub const EBADF: i32 = 9;
const EAGAIN: i32 = 11;
pub const ENOMEM: i32 = 12;
pub const EINVAL: i32 = 22;
const ENOSYS: i32 = 38;

static ERRNO: Local<i32> = Local::new(0);
static OUTPUT: Local<Option<Output>> = Local::new(None);

/// Always returns -1, the way C functions fail.
pub fn set_errno(error: i32) -> i32 {
    ERRNO.with(|errno| *errno = error);
    -1
}

pub fn errno() -> i32 {
    ERRNO.with(|errno| *errno)
}

/// The text for an error number.
#[unsafe(no_mangle)]
pub extern "C" fn strerror(error: i32) -> *const c_char {
    let text = match error {
        0 => c"Success",
        1 => c"Operation not permitted",
        ENOENT => c"No such file or directory",
        4 => c"Interrupted system call",
        5 => c"Input/output error",
        EBADF => c"Bad file descriptor",
        EAGAIN => c"Resource temporarily unavailable",
        ENOMEM => c"Cannot allocate memory",
        13 => c"Permission denied",
        14 => c"Bad address",
        16 => c"Device or resource busy",
        17 => c"File exists",
        20 => c"Not a directory",
        21 => c"Is a directory",
        EINVAL => c"Invalid argument",
        24 => c"Too many open files",
        25 => c"Inappropriate ioctl for device",
        27 => c"File too large",
        28 => c"No space left on device",
        29 => c"Illegal seek",
        30 => c"Read-only file system",
        32 => c"Broken pipe",
        33 => c"Numerical argument out of domain",
        34 => c"Numerical result out of range",
        36 => c"File name too long",
        ENOSYS => c"Function not implemented",
        39 => c"Directory not empty",
        71 => c"Protocol error",
        75 => c"Value too large for defined data type",
        95 => c"Operation not supported",
        104 => c"Connection reset by peer",
        110 => c"Connection timed out",
        111 => c"Connection refused",
        _ => c"Unknown error",
    };
    text.as_ptr()
}

#[unsafe(no_mangle)]
extern "C" fn __errno_location() -> *mut i32 {
    ERRNO.0.get()
}

pub fn set_output(output: Output) {
    OUTPUT.with(|o| *o = Some(output));
}

pub fn output(text: &[u8]) {
    if let Some(output) = OUTPUT.with(|o| *o) {
        output(text);
    }
}

// The process.

#[unsafe(no_mangle)]
extern "C" fn _exit(code: i32) -> ! {
    rt::exit(code as u64)
}

#[unsafe(no_mangle)]
extern "C" fn getpid() -> i32 {
    1
}

#[unsafe(no_mangle)]
extern "C" fn getppid() -> i32 {
    0
}

#[unsafe(no_mangle)]
extern "C" fn getpagesize() -> i32 {
    abi::FRAME_SIZE as i32
}

/// `struct utsname`, as on Linux.
#[repr(C)]
struct SystemName([[u8; 65]; 6]);

/// Says that this is Minux.
///
/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn uname(result: *mut SystemName) -> i32 {
    // All of Minux has the same version.
    let version = env!("CARGO_PKG_VERSION");
    let texts = ["Minux", "minux", version, version, "x86_64", ""];
    let mut names = SystemName([[0; 65]; 6]);
    for (name, text) in names.0.iter_mut().zip(texts) {
        name[..text.len()].copy_from_slice(text.as_bytes());
    }
    // SAFETY: the caller guarantees it.
    unsafe { result.write(names) };
    0
}

/// Knows nothing, which is a valid answer for every question.
#[unsafe(no_mangle)]
extern "C" fn getauxval(_kind: u64) -> u64 {
    set_errno(ENOENT);
    0
}

/// What `environ` points to: C strings, and then a null pointer.
struct Variables([*const c_char; MAX_VARIABLES + 1]);

const MAX_VARIABLES: usize = 64;

// SAFETY: `init` requires that there is only one thread.
unsafe impl Sync for EnvironmentPointer {}

static VARIABLES: Local<Variables> = Local::new(Variables([null(); MAX_VARIABLES + 1]));

// SAFETY: the strings are on the start page, which never changes.
unsafe impl Send for Variables {}

#[repr(transparent)]
struct EnvironmentPointer(core::cell::UnsafeCell<*const *const c_char>);

/// The environment variables. C code may change where this points.
#[unsafe(no_mangle)]
static environ: EnvironmentPointer = EnvironmentPointer(core::cell::UnsafeCell::new(null()));

/// Takes the variables that this program was started with.
pub fn set_environment() {
    let first = VARIABLES.with(|Variables(pointers)| {
        let all = rt::start::page().environment();
        for (pointer, variable) in pointers[..MAX_VARIABLES].iter_mut().zip(all) {
            *pointer = variable.as_ptr();
        }
        pointers.as_ptr()
    });
    // SAFETY: there is one thread, and nothing else uses it here.
    unsafe { *environ.0.get() = first };
}

/// Finds a variable in `environ`.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn getenv(name: *const c_char) -> *const c_char {
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    // SAFETY: there is one thread.
    let mut next = unsafe { *environ.0.get() };
    if next.is_null() {
        return null();
    }
    loop {
        // SAFETY: `environ` has pointers to C strings, up to a null pointer.
        let variable = unsafe { next.read() };
        if variable.is_null() {
            return null();
        }
        // SAFETY: as above.
        let text = unsafe { CStr::from_ptr(variable) }.to_bytes();
        if let Some([b'=', ..]) = text.strip_prefix(name) {
            return variable.wrapping_add(name.len() + 1);
        }
        next = next.wrapping_add(1);
    }
}

/// Nothing here runs with more rights than who started it.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn secure_getenv(name: *const c_char) -> *const c_char {
    // SAFETY: the caller guarantees it.
    unsafe { getenv(name) }
}

// Languages. There is only the one that C starts with.

fn is_known_locale(name: &CStr) -> bool {
    matches!(name.to_bytes(), b"" | b"C" | b"POSIX")
}

/// # Safety
/// `name` must be null or a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn setlocale(_category: i32, name: *const c_char) -> *const c_char {
    // SAFETY: the caller guarantees it.
    match name.is_null() || is_known_locale(unsafe { CStr::from_ptr(name) }) {
        true => c"C".as_ptr(),
        false => null(),
    }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn newlocale(
    _categories: i32,
    name: *const c_char,
    _base: *mut c_void,
) -> *mut c_void {
    // SAFETY: the caller guarantees it.
    if is_known_locale(unsafe { CStr::from_ptr(name) }) {
        // Nobody looks at what is there.
        return (&raw const NO_VARIABLES).cast_mut().cast();
    }
    set_errno(ENOENT);
    null_mut()
}

#[unsafe(no_mangle)]
extern "C" fn freelocale(_locale: *mut c_void) {}

// There are no shared libraries.

#[unsafe(no_mangle)]
extern "C" fn dlsym(_library: *mut c_void, _name: *const c_char) -> *mut c_void {
    null_mut()
}

#[unsafe(no_mangle)]
extern "C" fn dlerror() -> *mut c_char {
    null_mut()
}

// Threads. There is only one.

#[unsafe(no_mangle)]
extern "C" fn pthread_self() -> usize {
    1
}

/// Nothing ever forks.
#[unsafe(no_mangle)]
extern "C" fn pthread_atfork(
    _prepare: *const c_void,
    _parent: *const c_void,
    _child: *const c_void,
) -> i32 {
    0
}

/// Keys exist to clean up when a thread ends. Here that is when the program does,
/// and then the kernel cleans up. So the values are never needed again.
///
/// # Safety
/// `key` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_key_create(key: *mut u32, _clean_up: *const c_void) -> i32 {
    static KEYS: Local<u32> = Local::new(0);
    let new = KEYS.with(|keys| {
        *keys += 1;
        *keys
    });
    // SAFETY: the caller guarantees it.
    unsafe { key.write(new) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_setspecific(_key: u32, _value: *const c_void) -> i32 {
    0
}

#[unsafe(no_mangle)]
extern "C" fn sched_yield() -> i32 {
    yield_now();
    0
}

#[repr(C)]
struct Time {
    seconds: i64,
    nanoseconds: i64,
}

/// Every clock starts at boot, because Minux doesn't know the date.
///
/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn clock_gettime(_clock: i32, result: *mut Time) -> i32 {
    let now = clock() as i64;
    let time = Time {
        seconds: now / 1000,
        nanoseconds: now % 1000 * 1_000_000,
    };
    // SAFETY: the caller guarantees it.
    unsafe { result.write(time) };
    0
}

/// Nothing interrupts this, so no time is ever left.
///
/// # Safety
/// `time` must be valid for a read.
#[unsafe(no_mangle)]
unsafe extern "C" fn nanosleep(time: *const Time, _left: *mut Time) -> i32 {
    // SAFETY: the caller guarantees it.
    let Time {
        seconds,
        nanoseconds,
    } = unsafe { time.read() };
    let (Ok(seconds), Ok(nanoseconds @ 0..1_000_000_000)) =
        (u64::try_from(seconds), u64::try_from(nanoseconds))
    else {
        return set_errno(EINVAL);
    };
    let milliseconds = seconds.saturating_mul(1000);
    sleep(milliseconds.saturating_add(nanoseconds.div_ceil(1_000_000)));
    0
}

/// Blood makes one Linux syscall directly, `futex`, to wait for other threads
/// and to wake them.
///
/// # Safety
/// For `futex`, the address must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn syscall(number: i64, address: *const u32, operation: i32, value: u32) -> i64 {
    const FUTEX: i64 = 202;
    const WAIT: i32 = 0;
    const WAKE: i32 = 1;
    const WAIT_BITS: i32 = 9;
    /// The private and clock flags make no difference here.
    const OPERATION: i32 = 0x7f;

    if number != FUTEX {
        return set_errno(ENOSYS).into();
    }
    match operation & OPERATION {
        // Nobody else can be waiting.
        WAKE => 0,
        // SAFETY: the caller guarantees it.
        WAIT | WAIT_BITS if unsafe { address.read_volatile() } != value => set_errno(EAGAIN).into(),
        // Nobody else could ever wake it.
        WAIT | WAIT_BITS => panic!("the only thread waits for another"),
        _ => set_errno(ENOSYS).into(),
    }
}

/// # Safety
/// `text` must have `length` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn memchr(text: *const u8, byte: i32, length: usize) -> *const u8 {
    (0..length)
        .map(|offset| text.wrapping_add(offset))
        // SAFETY: the caller guarantees it.
        .find(|at| unsafe { at.read() } == byte as u8)
        .unwrap_or(null())
}

/// There are no directories, and names of files can have any slashes they like. So
/// this has nothing to do.
#[unsafe(no_mangle)]
extern "C" fn mkdir(_path: *const c_char, _mode: u32) -> i32 {
    0
}
