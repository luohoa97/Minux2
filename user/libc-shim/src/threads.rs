//! Signals and threads, for programs that never have either.

use crate::{
    Local,
    descriptors::{What, add_new},
    posix::{EINVAL, set_errno},
    stdlib::exit,
};
use alloc::vec::Vec;
use core::{ffi::c_void, ptr::null};
use rt::yield_now;

/// Handlers are never called, because nobody can send a signal.
///
/// # Safety
/// `old` must be null or have room for a `struct sigaction`.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigaction(_signal: i32, _new: *const c_void, old: *mut [u64; 19]) -> i32 {
    if !old.is_null() {
        // The default for all of them.
        // SAFETY: the caller guarantees it.
        unsafe { old.write([0; 19]) };
    }
    0
}

const _: () = assert!(size_of::<[u64; 19]>() == 152);

#[unsafe(no_mangle)]
extern "C" fn signal(_signal: i32, _handler: *const c_void) -> *const c_void {
    null()
}

/// # Safety
/// `old` must be null or have room for a `sigset_t`.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigprocmask(_how: i32, _new: *const u64, old: *mut [u64; 16]) -> i32 {
    if !old.is_null() {
        // SAFETY: the caller guarantees it.
        unsafe { old.write([0; 16]) };
    }
    0
}

/// # Safety
/// As for [`sigprocmask`].
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_sigmask(how: i32, new: *const u64, old: *mut [u64; 16]) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe { sigprocmask(how, new, old) }
}

#[unsafe(no_mangle)]
extern "C" fn signalfd(_number: i32, _mask: *const u64, flags: i32) -> i32 {
    add_new(What::Signals, flags)
}

/// Nothing catches it, so it ends the program, as it does on Linux for most signals.
#[unsafe(no_mangle)]
extern "C" fn raise(signal: i32) -> i32 {
    exit(128 + signal)
}

/// This program can only reach itself.
#[unsafe(no_mangle)]
extern "C" fn kill(process: i32, signal: i32) -> i32 {
    const ESRCH: i32 = 3;
    match (process, signal) {
        (1, 0) => 0,
        (1, signal) => raise(signal),
        _ => set_errno(ESRCH),
    }
}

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

#[unsafe(no_mangle)]
extern "C" fn sched_yield() -> i32 {
    yield_now();
    0
}

/// # Safety
/// `once` must be valid, and `f` a C function.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_once(once: *mut i32, f: extern "C" fn()) -> i32 {
    // SAFETY: the caller guarantees it.
    if unsafe { once.replace(1) } == 0 {
        f();
    }
    0
}

/// What the only thread has for each key.
static VALUES: Local<Vec<*const c_void>> = Local::new(Vec::new());

/// The function that cleans up when a thread ends is never called. No thread ends
/// before the program does.
///
/// # Safety
/// `key` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_key_create(key: *mut u32, _clean_up: *const c_void) -> i32 {
    let new = VALUES.with(|values| {
        values.push(null());
        values.len() as u32 - 1
    });
    // SAFETY: the caller guarantees it.
    unsafe { key.write(new) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_key_delete(_key: u32) -> i32 {
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_setspecific(key: u32, value: *const c_void) -> i32 {
    VALUES.with(|values| match values.get_mut(key as usize) {
        Some(old) => {
            *old = value;
            0
        }
        None => EINVAL,
    })
}

#[unsafe(no_mangle)]
extern "C" fn pthread_getspecific(key: u32) -> *const c_void {
    VALUES.with(|values| values.get(key as usize).copied().unwrap_or(null()))
}
