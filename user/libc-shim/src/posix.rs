//! Everything that isn't memory. Most of these answer that something doesn't
//! exist.

use crate::{Local, Output};
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::{null, null_mut},
    slice,
};
use rt::{clock, sleep, yield_now};

pub const ENOENT: i32 = 2;
pub const EBADF: i32 = 9;
const EAGAIN: i32 = 11;
pub const ENOMEM: i32 = 12;
pub const EINVAL: i32 = 22;
pub const EMFILE: i32 = 24;
const ENOSYS: i32 = 38;

static ERRNO: Local<i32> = Local::new(0);
static OUTPUT: Local<Option<Output>> = Local::new(None);

/// Always returns -1, the way C functions fail.
pub fn set_errno(error: i32) -> i32 {
    ERRNO.with(|errno| *errno = error);
    -1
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

// Files. Only 1 and 2 exist, and both go to the program's output.

/// # Safety
/// `text` must have `length` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn write(file: i32, text: *const u8, length: usize) -> isize {
    if !matches!(file, 1 | 2) {
        return set_errno(EBADF) as isize;
    }
    if length > 0 {
        // SAFETY: the caller guarantees it.
        output(unsafe { slice::from_raw_parts(text, length) });
    }
    length as isize
}

#[unsafe(no_mangle)]
extern "C" fn open(_path: *const c_char, _flags: i32, _mode: u32) -> i32 {
    set_errno(ENOENT)
}

#[unsafe(no_mangle)]
extern "C" fn read(_file: i32, _buffer: *mut u8, _length: usize) -> isize {
    set_errno(EBADF) as isize
}

#[unsafe(no_mangle)]
extern "C" fn close(_file: i32) -> i32 {
    set_errno(EBADF)
}

#[unsafe(no_mangle)]
extern "C" fn fstat(_file: i32, _result: *mut c_void) -> i32 {
    set_errno(EBADF)
}

#[unsafe(no_mangle)]
extern "C" fn fcntl(_file: i32, _command: i32, _argument: u64) -> i32 {
    set_errno(EBADF)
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
