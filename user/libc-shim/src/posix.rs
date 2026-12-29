//! Everything that isn't memory. Most of these answer that something doesn't
//! exist.

use crate::{
    Local, Output,
    format::{Buffer, format},
};
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::{null, null_mut},
    slice,
};
use rt::{clock, sleep, yield_now};

const ENOENT: i32 = 2;
const EBADF: i32 = 9;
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

#[unsafe(no_mangle)]
extern "C" fn __errno_location() -> *mut i32 {
    ERRNO.0.get()
}

pub fn set_output(output: Output) {
    OUTPUT.with(|o| *o = Some(output));
}

fn output(text: &[u8]) {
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

/// # Safety
/// As for `printf` in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn dprintf(file: i32, text: *const c_char, mut arguments: ...) -> i32 {
    let mut bytes = [0; 512];
    let mut buffer = Buffer {
        bytes: &mut bytes,
        length: 0,
    };
    // SAFETY: the caller guarantees it.
    let result = unsafe { format(&mut buffer, CStr::from_ptr(text), &mut arguments) };
    let length = buffer.length.min(bytes.len());
    // SAFETY: the bytes are right here.
    let written = unsafe { write(file, bytes.as_ptr(), length) };
    if result.is_ok() {
        written as i32
    } else {
        set_errno(EINVAL)
    }
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn snprintf(
    result: *mut u8,
    size: usize,
    text: *const c_char,
    mut arguments: ...
) -> i32 {
    // The last byte is for the zero at the end.
    let room = size.saturating_sub(1);
    let bytes = if room == 0 {
        &mut []
    } else {
        // SAFETY: the caller guarantees `size` bytes.
        unsafe { slice::from_raw_parts_mut(result, room) }
    };
    let mut buffer = Buffer { bytes, length: 0 };
    // SAFETY: the caller guarantees it.
    let done = unsafe { format(&mut buffer, CStr::from_ptr(text), &mut arguments) };
    let length = buffer.length;
    if size > 0 {
        // SAFETY: at most `room`, which is inside.
        unsafe { result.add(length.min(room)).write(0) };
    }
    if done.is_ok() {
        length as i32
    } else {
        set_errno(EINVAL)
    }
}

// The process.

#[unsafe(no_mangle)]
extern "C" fn _exit(code: i32) -> ! {
    rt::exit(code as u64)
}

/// Programs on Minux end without running anything.
#[unsafe(no_mangle)]
extern "C" fn atexit(_function: *const c_void) -> i32 {
    0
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

#[repr(transparent)]
struct Environment([*const c_char; 1]);

// SAFETY: it's a null pointer, and nothing changes it.
unsafe impl Sync for Environment {}

static NO_VARIABLES: Environment = Environment([null()]);

#[repr(transparent)]
struct EnvironmentPointer(*const Environment);

// SAFETY: as above.
unsafe impl Sync for EnvironmentPointer {}

/// The environment variables, of which there are none.
#[unsafe(no_mangle)]
static environ: EnvironmentPointer = EnvironmentPointer(&raw const NO_VARIABLES);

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
