//! One lock for everything that the threads of a program share in here.
//!
//! Each C function that looks at or changes such things holds it from start to end,
//! and lets go of it only while it waits for something. A thread can hold it more than
//! once, so functions can call each other. While a program has only one thread, it does
//! nothing.
//!
//! A thread that can't have the lock looks a few times, and then sleeps until another one
//! gives it back. Asking the kernel over and over instead made programs with many threads,
//! such as browsers, spend most of their time on that.

use crate::threads;
use abi::{Error, kind, rights};
use core::{
    hint,
    marker::PhantomData,
    mem,
    sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
};
use rt::{
    Notification,
    object::{Source, copy, make},
    yield_now,
};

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
    if OWNER.load(Ordering::Relaxed) != this && !try_take(this) {
        wait_for(this);
    }
    TIMES.fetch_add(times, Ordering::Relaxed);
}

fn try_take(this: usize) -> bool {
    OWNER
        .compare_exchange(0, this, Ordering::SeqCst, Ordering::Relaxed)
        .is_ok()
}

fn give_back(times: u32) {
    if TIMES.fetch_sub(times, Ordering::Relaxed) == times {
        // Before it looks for others, because they say that they wait before they try again.
        OWNER.store(0, Ordering::SeqCst);
        wake_one();
    }
}

/// How many threads can wait, one in each place.
pub const PLACES: usize = 256;
/// How often a thread looks before it sleeps. Most hold the lock for less than that.
const LOOKS: usize = 100;

/// What the thread in each place sleeps on, and the same with a bit, which wakes it. Zero if
/// there is none yet. They stay until the program ends, for the next thread there.
static BEDS: [AtomicU64; PLACES] = [const { AtomicU64::new(0) }; PLACES];
static BELLS: [AtomicU64; PLACES] = [const { AtomicU64::new(0) }; PLACES];
/// A bit for each place whose thread waits and wasn't woken yet.
static WAITING: [AtomicU64; PLACES / 64] = [const { AtomicU64::new(0) }; PLACES / 64];
/// Whether a thread was woken and didn't try yet. Then there is no need for another one.
static IS_WAKING: AtomicBool = AtomicBool::new(false);
/// The place to look at first, so that everyone gets a turn.
static TURN: AtomicUsize = AtomicUsize::new(0);

/// Lets the thread in this place sleep while it waits for the lock.
pub fn make_bed(place: usize, memory: impl Source) -> Result<(), Error> {
    if BEDS[place].load(Ordering::Relaxed) == 0 {
        let bed = make(memory, kind::NOTIFICATION)?;
        let bell = copy(bed, rights::SEND, 1)?;
        BELLS[place].store(bell, Ordering::Relaxed);
        BEDS[place].store(bed, Ordering::Release);
    }
    Ok(())
}

#[cold]
fn wait_for(this: usize) {
    for _ in 0..LOOKS {
        hint::spin_loop();
        if OWNER.load(Ordering::Relaxed) == 0 && try_take(this) {
            return;
        }
    }
    let place = threads::place();
    let bed = BEDS[place].load(Ordering::Acquire);
    let (word, bit) = (&WAITING[place / 64], 1 << (place % 64));
    loop {
        word.fetch_or(bit, Ordering::SeqCst);
        if try_take(this) {
            // If someone took the bit away, they count on this one.
            if word.fetch_and(!bit, Ordering::SeqCst) & bit == 0 {
                IS_WAKING.store(false, Ordering::SeqCst);
            }
            return;
        }
        // It can't fail with a real one.
        if bed == 0 || Notification(bed).wait().is_err() {
            yield_now();
        }
        IS_WAKING.store(false, Ordering::SeqCst);
    }
}

/// Wakes a thread that waits, unless one is on its way already.
fn wake_one() {
    let anyone = || WAITING.iter().any(|w| w.load(Ordering::SeqCst) != 0);
    while anyone() && !IS_WAKING.swap(true, Ordering::SeqCst) {
        let first = TURN.load(Ordering::Relaxed);
        for place in (first..PLACES).chain(0..first) {
            let (word, bit) = (&WAITING[place / 64], 1 << (place % 64));
            if word.load(Ordering::SeqCst) & bit != 0
                && word.fetch_and(!bit, Ordering::SeqCst) & bit != 0
            {
                TURN.store((place + 1) % PLACES, Ordering::Relaxed);
                let _ = Notification(BELLS[place].load(Ordering::Relaxed)).notify();
                return;
            }
        }
        // Someone may have come since, and others saw that one is on its way.
        IS_WAKING.store(false, Ordering::SeqCst);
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
