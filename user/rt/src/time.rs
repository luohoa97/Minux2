//! What time it is. The kernel only counts in steps of [`abi::CLOCK_STEP`], but the CPU has a
//! counter that a program can read by itself. So the kernel is only asked every few steps,
//! and browsers, which want to know the time very often, don't wait for it.

use crate::syscall;
use core::{
    arch::x86_64::_rdtsc,
    sync::atomic::{AtomicU64, AtomicUsize, Ordering},
};

const STEP: u64 = abi::CLOCK_STEP * 1_000_000;

/// What the kernel said last. Threads read it without a lock, so [`VERSION`] goes up before
/// and after each change, and is odd in between.
static VERSION: AtomicU64 = AtomicU64::new(0);
/// The time in nanoseconds at the start of a step, the CPU's counter then, and how much that
/// goes up in a step.
static START: AtomicU64 = AtomicU64::new(0);
static COUNT: AtomicU64 = AtomicU64::new(0);
static EACH: AtomicU64 = AtomicU64::new(0);
/// The latest time that anyone got.
static LATEST: AtomicU64 = AtomicU64::new(0);
/// One more than the date, or zero if nobody asked yet.
static DATE: AtomicU64 = AtomicU64::new(0);

fn count() -> u64 {
    // SAFETY: every CPU that the kernel supports has it, and programs may read it.
    unsafe { _rdtsc() }
}

fn ask() -> [u64; 4] {
    // SAFETY: changes nothing in this program.
    unsafe { syscall(abi::CLOCK, [0; 6]) }.expect("reading the clock can't fail")
}

/// The time after a start, at most this many steps later.
fn time(start: u64, count_then: u64, each: u64, steps: u64) -> Option<u64> {
    // The counters of two CPUs can differ a little.
    let since = count().saturating_sub(count_then);
    let after = u128::from(since) * u128::from(STEP) / u128::from(each.max(1));
    (after < u128::from(steps * STEP)).then_some(start + after as u64)
}

/// The time by what the kernel said last, unless that is too old or changes right now.
fn remembered() -> Option<u64> {
    let version = VERSION.load(Ordering::Acquire);
    let [start, count, each] = [&START, &COUNT, &EACH].map(|v| v.load(Ordering::Acquire));
    let is_whole = version % 2 == 0 && VERSION.load(Ordering::Acquire) == version;
    if !is_whole || each == 0 {
        return None;
    }
    time(start, count, each, 2)
}

fn ask_again() -> u64 {
    let [milliseconds, _, count, each] = ask();
    let start = milliseconds * 1_000_000;
    let version = VERSION.load(Ordering::Relaxed);
    let is_mine = version % 2 == 0
        && VERSION
            .compare_exchange(version, version + 1, Ordering::AcqRel, Ordering::Relaxed)
            .is_ok();
    // Someone else changes it otherwise.
    if is_mine {
        START.store(start, Ordering::Release);
        COUNT.store(count, Ordering::Release);
        EACH.store(each, Ordering::Release);
        VERSION.store(version + 2, Ordering::Release);
    }
    if each == 0 {
        return start;
    }
    // The next step can be late, but then the kernel's clock still stands at this one.
    time(start, count, each, 1).unwrap_or(start + STEP - 1)
}

/// Nanoseconds since boot, which never go back. Nothing that waits is as exact as this.
pub fn nanoseconds() -> u64 {
    let now = remembered().unwrap_or_else(ask_again);
    LATEST.fetch_max(now, Ordering::Relaxed).max(now)
}

/// Milliseconds since boot.
pub fn clock() -> u64 {
    nanoseconds() / 1_000_000
}

/// When the computer started, in seconds since 1970, or 0 if it doesn't know the date.
pub fn date_at_boot() -> u64 {
    match DATE.load(Ordering::Relaxed) {
        0 => {
            let [_, date, ..] = ask();
            DATE.store(date + 1, Ordering::Relaxed);
            date
        }
        date => date - 1,
    }
}

/// How many CPUs there are, which is how many threads can run at once.
pub fn cpus() -> usize {
    static CPUS: AtomicUsize = AtomicUsize::new(0);
    match CPUS.load(Ordering::Relaxed) {
        0 => {
            // SAFETY: changes nothing in this program. Older kernels don't know this.
            let result = unsafe { syscall(abi::CPUS, [0; 6]) };
            let count = result.map_or(1, |[count, ..]| count as usize).max(1);
            CPUS.store(count, Ordering::Relaxed);
            count
        }
        count => count,
    }
}
