//! The rarer parts of `pthread.h`: barriers, spin locks and settings.
//!
//! A setting that Minux can't carry out is an error, so that a program finds out.

use crate::{
    lock::hold,
    posix::EINVAL,
    threads::{wait_for_word, wake},
};
use core::{
    cell::Cell,
    ffi::{c_int, c_void},
    sync::atomic::{AtomicU32, Ordering},
};
use rt::yield_now;

const EBUSY: i32 = 16;
const ENOTSUP: i32 = 95;

/// `pthread_barrier_t`, which has 32 bytes.
#[repr(C)]
struct Barrier {
    /// How many it waits for.
    count: u32,
    /// How many are here. Only changes with the lock.
    here: Cell<u32>,
    /// Counts how often everyone was here.
    round: AtomicU32,
    unused: [u32; 5],
}

const _: () = assert!(size_of::<Barrier>() == 32);

/// # Safety
/// `barrier` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_barrier_init(
    barrier: *mut Barrier,
    _how: *const c_int,
    count: u32,
) -> i32 {
    if count == 0 {
        return EINVAL;
    }
    let new = Barrier {
        count,
        here: Cell::new(0),
        round: AtomicU32::new(0),
        unused: [0; 5],
    };
    // SAFETY: the caller guarantees it.
    unsafe { barrier.write(new) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_barrier_destroy(_barrier: *mut Barrier) -> i32 {
    0
}

/// Returns -1 for one of the threads, and 0 for the others.
///
/// # Safety
/// `barrier` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_barrier_wait(barrier: *const Barrier) -> i32 {
    const LAST: i32 = -1;
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let (count, here, word) = unsafe {
        let barrier = &*barrier;
        (barrier.count, &barrier.here, barrier.round.as_ptr())
    };
    if here.get() + 1 == count {
        here.set(0);
        // SAFETY: as above, and only threads with the lock change it.
        unsafe { word.write_volatile(word.read_volatile().wrapping_add(1)) };
        wake(word, u32::MAX);
        return LAST;
    }
    here.set(here.get() + 1);
    // Nobody can change it before this waits, and only `wake` ends that. After it, the
    // barrier may already be gone, so this must not look at it again.
    // SAFETY: as above.
    unsafe { wait_for_word(word, word.read_volatile(), None) };
    0
}

// Spin locks. There is one CPU, so the others get a turn at once.

/// # Safety
/// `lock` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_spin_init(lock: *mut u32, _shared: c_int) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { lock.write(0) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_spin_destroy(_lock: *mut u32) -> i32 {
    0
}

/// # Safety
/// `lock` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_spin_trylock(lock: *const AtomicU32) -> i32 {
    // SAFETY: the caller guarantees it.
    match unsafe { &*lock }.swap(1, Ordering::Acquire) {
        0 => 0,
        _ => EBUSY,
    }
}

/// # Safety
/// `lock` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_spin_lock(lock: *const AtomicU32) -> i32 {
    // SAFETY: passed on to the caller.
    while unsafe { pthread_spin_trylock(lock) } != 0 {
        yield_now();
    }
    0
}

/// # Safety
/// `lock` must be one that the thread has.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_spin_unlock(lock: *const AtomicU32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { &*lock }.store(0, Ordering::Release);
    0
}

// Settings.

macro_rules! only_setting {
    ($($name:ident: $value:literal;)*) => { $(
        /// There is only this one.
        #[unsafe(no_mangle)]
        extern "C" fn $name(_attributes: *mut c_void, value: c_int) -> i32 {
            if value == $value { 0 } else { ENOTSUP }
        }
    )* };
}

only_setting! {
    // Not shared with other programs.
    pthread_mutexattr_setpshared: 0;
    pthread_condattr_setpshared: 0;
    pthread_rwlockattr_setpshared: 0;
    pthread_barrierattr_setpshared: 0;
    pthread_mutexattr_setrobust: 0;
    pthread_mutexattr_setprotocol: 0;
    // All threads of the system compete for the CPU.
    pthread_attr_setscope: 0;
}

macro_rules! fixed_settings {
    ($($name:ident)*) => { $(
        /// # Safety
        /// `value` must be valid for a write.
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name(_attributes: *const c_void, value: *mut c_int) -> i32 {
            // SAFETY: the caller guarantees it.
            unsafe { value.write(0) };
            0
        }
    )* };
}

fixed_settings! {
    pthread_mutexattr_getpshared
    pthread_condattr_getpshared
    pthread_rwlockattr_getpshared
    pthread_barrierattr_getpshared
    pthread_mutexattr_getrobust
    pthread_mutexattr_getprotocol
    pthread_attr_getscope
}

macro_rules! no_settings {
    ($($name:ident)*) => { $(
        #[unsafe(no_mangle)]
        extern "C" fn $name(_attributes: *mut c_int) -> i32 {
            0
        }
    )* };
}

no_settings! {
    pthread_rwlockattr_init
    pthread_rwlockattr_destroy
    pthread_barrierattr_init
    pthread_barrierattr_destroy
}

/// # Safety
/// `old` must be null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_setcanceltype(kind: c_int, old: *mut c_int) -> i32 {
    if !(0..=1).contains(&kind) {
        return EINVAL;
    }
    if !old.is_null() {
        // SAFETY: the caller guarantees it.
        unsafe { old.write(0) };
    }
    0
}
