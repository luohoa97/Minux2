//! One lock for everything that the threads of a program share in here.
//!
//! Each C function that looks at or changes such things holds it from start to end,
//! and lets go of it only while it waits for something. A thread can hold it more than
//! once, so functions can call each other. While a program has only one thread, it does
//! nothing.

use crate::threads;
use core::{
    marker::PhantomData,
    mem,
    sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
};
use rt::yield_now;

/// Set before there is a second thread, and never again.
static IS_NEEDED: AtomicBool = AtomicBool::new(false);
/// The number of the thread that has the lock, or zero.
static OWNER: AtomicUsize = AtomicUsize::new(0);
/// How often that thread holds it. Only that thread uses this.
static TIMES: AtomicU32 = AtomicU32::new(0);

/// The thread has the lock until this is gone.
pub struct Held(PhantomData<*const ()>);

/// The thread gets the lock back, as often as it held it, when this is gone.
pub struct Paused {
    times: u32,
    is_here: PhantomData<*const ()>,
}

/// Call this before the second thread starts, and without the lock.
pub fn turn_on() {
    IS_NEEDED.store(true, Ordering::Relaxed);
}

pub fn is_on() -> bool {
    IS_NEEDED.load(Ordering::Relaxed)
}

fn take(times: u32) {
    let this = threads::number();
    if OWNER.load(Ordering::Relaxed) != this {
        // Nobody holds it for long, unless that thread waits for a CPU itself.
        while OWNER
            .compare_exchange(0, this, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            yield_now();
        }
    }
    TIMES.fetch_add(times, Ordering::Relaxed);
}

fn give_back(times: u32) {
    if TIMES.fetch_sub(times, Ordering::Relaxed) == times {
        OWNER.store(0, Ordering::Release);
    }
}

pub fn hold() -> Held {
    if is_on() {
        take(1);
    }
    Held(PhantomData)
}

/// For `flockfile`. The thread keeps it until [`let_go`].
pub fn keep() {
    mem::forget(hold());
}

/// Gives back what [`keep`] took.
pub fn let_go() {
    drop(Held(PhantomData));
}

impl Drop for Held {
    fn drop(&mut self) {
        if is_on() {
            give_back(1);
        }
    }
}

/// Lets other threads have the lock for a while. The caller must hold it, and must not
/// have references to anything that it protects.
pub fn pause() -> Paused {
    let times = if is_on() {
        TIMES.load(Ordering::Relaxed)
    } else {
        0
    };
    if times > 0 {
        give_back(times);
    }
    Paused {
        times,
        is_here: PhantomData,
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        if self.times > 0 {
            take(self.times);
        }
    }
}
