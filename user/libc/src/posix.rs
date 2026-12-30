//! Everything that isn't memory. Most of these answer that something doesn't
//! exist.

use crate::{Local, Output, descriptors::get, lock::hold, proc, threads};
use alloc::rc::Rc;
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::{null, null_mut},
    sync::atomic::{AtomicPtr, AtomicU64, Ordering},
};
use rt::{now, random, sleep};

const ENOENT: i32 = 2;
const EIO: i32 = 5;
pub const EBADF: i32 = 9;
pub const ENOMEM: i32 = 12;
pub const EACCES: i32 = 13;
pub const EEXIST: i32 = 17;
pub const EINVAL: i32 = 22;
pub const ENOSYS: i32 = 38;

static OUTPUT: Local<Option<Output>> = Local::new(None);

/// Always returns -1, the way C functions fail.
pub fn set_errno(error: i32) -> i32 {
    // SAFETY: only this thread uses it.
    unsafe { *threads::errno() = error };
    -1
}

pub fn errno() -> i32 {
    // SAFETY: only this thread uses it.
    unsafe { *threads::errno() }
}

unsafe extern "C" {
    /// The text for an error number.
    pub safe fn strerror(error: i32) -> *const c_char;
    /// The only locale, in `support.c`.
    static minux_locale: c_void;
}

#[unsafe(no_mangle)]
extern "C" fn __errno_location() -> *mut i32 {
    threads::errno()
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
    crate::vfork::end_child(crate::vfork::SOMEONE);
    threads::end_program(code as u64)
}

#[unsafe(no_mangle)]
extern "C" fn setsid() -> i32 {
    1
}

/// A copy of a program would need everything that it has. See `posix_spawn` instead.
#[unsafe(no_mangle)]
extern "C" fn fork() -> i32 {
    set_errno(ENOSYS)
}

#[unsafe(no_mangle)]
extern "C" fn system(command: *const c_char) -> i32 {
    // Asks whether there is a shell.
    if command.is_null() {
        return 0;
    }
    set_errno(ENOSYS)
}

/// What the program was started as, without the directory. It's only for messages.
#[unsafe(no_mangle)]
static program_invocation_short_name: AtomicPtr<c_char> =
    AtomicPtr::new(c"program".as_ptr().cast_mut());

pub fn set_program_name() {
    if let Some(name) = rt::start::page().arguments().next() {
        let path = name.to_bytes();
        let start = path.iter().rposition(|byte| *byte == b'/');
        let start = start.map_or(0, |slash| slash + 1);
        if start < path.len() {
            let name = path[start..].as_ptr().cast_mut().cast();
            program_invocation_short_name.store(name, Ordering::Relaxed);
        }
    }
}

/// The compiler calls this to count the bits of a number.
#[unsafe(no_mangle)]
extern "C" fn __popcountdi2(number: u64) -> i32 {
    // `count_ones` would become a call to this.
    let mut rest = number;
    let mut count = 0;
    while rest != 0 {
        rest &= rest - 1;
        count += 1;
    }
    count
}

#[unsafe(no_mangle)]
extern "C" fn getpid() -> i32 {
    proc::own_numbers().map_or(1, |(process, _)| process)
}

/// The number of the first thread is that of the program, as on Linux.
#[unsafe(no_mangle)]
extern "C" fn gettid() -> i32 {
    match threads::number() {
        threads::MAIN => getpid(),
        other => getpid() + 1 + other as i32,
    }
}

#[unsafe(no_mangle)]
extern "C" fn getppid() -> i32 {
    // The one that started it is number 1 there.
    proc::own_numbers().map_or(0, |_| 1)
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

pub fn environment() -> *const *const c_char {
    // SAFETY: only one thread at a time may change the environment.
    unsafe { *environ.0.get() }
}

/// Finds a variable in `environ`.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn getenv(name: *const c_char) -> *const c_char {
    let _lock = hold();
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

/// Where `environ` has the variable, if it does, and where the list ends.
fn find_variable(name: &[u8]) -> (Option<*mut *const c_char>, usize) {
    // SAFETY: there is one thread.
    let first = unsafe { *environ.0.get() }.cast_mut();
    let (mut found, mut count) = (None, 0);
    while !first.is_null() {
        let place = first.wrapping_add(count);
        // SAFETY: `environ` has pointers to C strings, up to a null pointer.
        let text = unsafe {
            if (*place).is_null() {
                break;
            }
            CStr::from_ptr(*place).to_bytes()
        };
        if found.is_none() && matches!(text.strip_prefix(name), Some([b'=', ..])) {
            found = Some(place);
        }
        count += 1;
    }
    (found, count)
}

/// Whether a variable can have this name.
fn is_name(name: &[u8]) -> bool {
    !name.is_empty() && !name.contains(&b'=')
}

/// Only this program sees the change. The old text stays, because `getenv` may have
/// given it to someone.
///
/// # Safety
/// `name` and `value` must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn setenv(name: *const c_char, value: *const c_char, replaces: i32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let (name, value) = unsafe {
        (
            CStr::from_ptr(name).to_bytes(),
            CStr::from_ptr(value).to_bytes_with_nul(),
        )
    };
    if !is_name(name) {
        return set_errno(EINVAL);
    }
    let (found, count) = find_variable(name);
    if found.is_some() && replaces == 0 {
        return 0;
    }
    if found.is_none() && count == MAX_VARIABLES {
        return set_errno(ENOMEM);
    }
    let text = crate::heap::malloc(name.len() + 1 + value.len()).cast::<u8>();
    if text.is_null() {
        return set_errno(ENOMEM);
    }
    // SAFETY: that's how much was allocated, and it's new.
    unsafe {
        text.copy_from_nonoverlapping(name.as_ptr(), name.len());
        text.add(name.len()).write(b'=');
        text.add(name.len() + 1)
            .copy_from_nonoverlapping(value.as_ptr(), value.len());
    }
    if let Some(place) = found {
        // SAFETY: `find_variable` found it in the list.
        unsafe { *place = text.cast() };
        return 0;
    }
    VARIABLES.with(|Variables(pointers)| {
        // SAFETY: there is one thread, and `count` pointers are in the list. It may be
        // this one, or one that C code made.
        unsafe {
            if count > 0 {
                core::ptr::copy(*environ.0.get(), pointers.as_mut_ptr(), count);
            }
            *environ.0.get() = pointers.as_ptr();
        }
        pointers[count] = text.cast();
        pointers[count + 1] = null();
    });
    0
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn unsetenv(name: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    if !is_name(name) {
        return set_errno(EINVAL);
    }
    while let (Some(mut place), _) = find_variable(name) {
        // SAFETY: it's in the list, which ends with a null pointer.
        unsafe {
            while !(*place).is_null() {
                *place = *place.add(1);
                place = place.add(1);
            }
        }
    }
    0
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

/// `struct lconv`.
#[repr(C)]
struct NumberFormat {
    decimal_point: *const c_char,
    /// The separators, the currency and the signs.
    texts: [*const c_char; 9],
    /// How to write money.
    numbers: [c_char; 14],
}

// SAFETY: nobody changes what the pointers point to.
unsafe impl Sync for NumberFormat {}

#[unsafe(no_mangle)]
extern "C" fn localeconv() -> *const NumberFormat {
    static FORMAT: NumberFormat = NumberFormat {
        decimal_point: c".".as_ptr(),
        texts: [c"".as_ptr(); 9],
        // The `C` locale says nothing about them.
        numbers: [c_char::MAX; 14],
    };
    &FORMAT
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
        return (&raw const minux_locale).cast_mut();
    }
    set_errno(ENOENT);
    null_mut()
}

#[unsafe(no_mangle)]
extern "C" fn freelocale(_locale: *mut c_void) {}

/// `struct timespec`.
#[repr(C)]
pub struct Time {
    pub seconds: i64,
    pub nanoseconds: i64,
}

impl Time {
    pub fn from_milliseconds(all: u64) -> Self {
        Self {
            seconds: (all / 1000) as i64,
            nanoseconds: (all % 1000 * 1_000_000) as i64,
        }
    }

    fn from_microseconds(all: u64) -> Self {
        Self {
            seconds: (all / 1_000_000) as i64,
            nanoseconds: (all % 1_000_000 * 1000) as i64,
        }
    }

    /// Rounded up, so that nothing happens too early. There are none if it makes no
    /// sense.
    pub fn milliseconds(&self) -> Option<u64> {
        let seconds = u64::try_from(self.seconds).ok()?;
        let nanoseconds = u64::try_from(self.nanoseconds).ok()?;
        let rest = nanoseconds.div_ceil(1_000_000);
        (nanoseconds < 1_000_000_000).then(|| seconds.saturating_mul(1000).saturating_add(rest))
    }
}

const CLOCK_REALTIME: i32 = 0;
const CLOCK_PROCESS_CPUTIME_ID: i32 = 2;
/// The kernel only knows the sum of all threads, so this gets that, too.
const CLOCK_THREAD_CPUTIME_ID: i32 = 3;
const CLOCK_REALTIME_COARSE: i32 = 5;

/// Whether this clock knows the date. The others start at boot.
pub fn has_date(clock: i32) -> bool {
    matches!(clock, CLOCK_REALTIME | CLOCK_REALTIME_COARSE)
}

///
/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn clock_gettime(clock: i32, result: *mut Time) -> i32 {
    let time = match clock {
        CLOCK_PROCESS_CPUTIME_ID | CLOCK_THREAD_CPUTIME_ID => {
            Time::from_microseconds(crate::system::own_cpu_time())
        }
        _ if has_date(clock) => Time::from_milliseconds(now()),
        _ => Time::from_milliseconds(rt::clock()),
    };
    // SAFETY: the caller guarantees it.
    unsafe { result.write(time) };
    0
}

/// The date in microseconds, which is always later than the last one. The kernel's clock
/// stands still for [`abi::CLOCK_STEP`], and a program that does things in parts, each
/// later than the one before, must not wait that long for every part. NetSurf does that
/// for every ten elements of a page.
fn precise_now() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let start = now() * 1000;
    let end = start + abi::CLOCK_STEP * 1000 - 1;
    let next = |last: u64| (last + 1).clamp(start, end);
    let last = LAST.update(Ordering::Relaxed, Ordering::Relaxed, next);
    next(last)
}

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn gettimeofday(result: *mut [i64; 2], _zone: *mut c_void) -> i32 {
    let now = precise_now() as i64;
    // SAFETY: the caller guarantees it.
    unsafe { result.write([now / 1_000_000, now % 1_000_000]) };
    0
}

/// # Safety
/// `to` must be valid for writes of `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn getentropy(to: *mut u8, size: usize) -> i32 {
    const MAX: usize = 256;
    if size > MAX {
        return set_errno(EIO);
    }
    let mut bytes = [0; MAX];
    if random::fill(&mut bytes[..size]).is_err() {
        return set_errno(ENOSYS);
    }
    // SAFETY: the caller guarantees it.
    unsafe { to.copy_from_nonoverlapping(bytes.as_ptr(), size) };
    0
}

/// # Safety
/// `result` must be null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn clock_getres(_clock: i32, result: *mut Time) -> i32 {
    if !result.is_null() {
        // SAFETY: the caller guarantees it.
        unsafe { result.write(Time::from_milliseconds(1)) };
    }
    0
}

/// Nothing interrupts this, so no time is ever left.
///
/// # Safety
/// `time` must be valid for a read.
#[unsafe(no_mangle)]
unsafe extern "C" fn nanosleep(time: *const Time, _left: *mut Time) -> i32 {
    // SAFETY: the caller guarantees it.
    let Some(milliseconds) = (unsafe { (*time).milliseconds() }) else {
        return set_errno(EINVAL);
    };
    sleep(milliseconds);
    0
}

/// Rust and Blood make one Linux syscall directly, `futex`, to wait for other threads
/// and to wake them. Mesa has another one, `kcmp`, to compare open files.
///
/// # Safety
/// For `futex`, the address must be valid, and `limit` null or valid when it waits.
#[unsafe(no_mangle)]
unsafe extern "C" fn syscall(
    number: i64,
    address: *const u32,
    operation: i32,
    value: u32,
    limit: *const Time,
    last: usize,
) -> i64 {
    const FUTEX: i64 = 202;
    const GETTID: i64 = 186;
    const GETRANDOM: i64 = 318;
    const EXIT_GROUP: i64 = 231;
    const COMPARE: i64 = 312;
    const WAIT: i32 = 0;
    const WAKE: i32 = 1;
    const WAIT_BITS: i32 = 9;
    const WAKE_BITS: i32 = 10;
    /// The private and clock flags make no difference here.
    const OPERATION: i32 = 0x7f;

    if number == GETRANDOM {
        // SAFETY: the caller guarantees it.
        return unsafe {
            crate::system::getrandom(address.cast_mut().cast(), operation as usize, value)
        } as i64;
    }
    if number == COMPARE && value == 0 {
        // Whether two numbers stand for the same open file. Both are in this program.
        return match (get(limit as usize as i32), get(last as i32)) {
            (Ok(first), Ok(second)) => (!Rc::ptr_eq(&first, &second)).into(),
            _ => set_errno(EBADF).into(),
        };
    }
    if number == GETTID {
        return gettid().into();
    }
    if number == EXIT_GROUP {
        _exit(address.addr() as i32);
    }
    if number != FUTEX {
        return set_errno(ENOSYS).into();
    }
    match operation & OPERATION {
        WAKE | WAKE_BITS => threads::wake(address, value).into(),
        WAIT | WAIT_BITS => {
            // SAFETY: the caller guarantees it.
            let limit = match unsafe { limit.as_ref() }.map(Time::milliseconds) {
                Some(None) => return set_errno(EINVAL).into(),
                limit => limit.flatten(),
            };
            // Only the second kind has a time instead of how long it takes.
            let start = if operation & OPERATION == WAIT {
                rt::clock()
            } else {
                0
            };
            let end = limit.map(|limit| threads::since_boot(start.saturating_add(limit)));
            // SAFETY: as above.
            match unsafe { threads::wait_for_word(address, value, end) } {
                0 => 0,
                error => set_errno(error).into(),
            }
        }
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
