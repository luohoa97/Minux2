//! The 100 Hz tick, from the legacy timer (PIT) and interrupt controller (PIC).
//! They are simpler than the APIC. Only the first CPU gets the tick, and passes it on
//! to those that should switch threads.

use crate::{
    apic, interrupts, limine,
    port::{inb, outb},
    smp,
    trap::IRQ_BASE,
};
use core::sync::atomic::{AtomicU64, Ordering};

pub const TICKS_PER_SECOND: u64 = 100;

const PIT_FREQUENCY: u64 = 1_193_182;
const PIT_CHANNEL_0: u16 = 0x40;
const PIT_COMMAND: u16 = 0x43;

const TIMER_LINE: u16 = 0;

static TICKS: AtomicU64 = AtomicU64::new(0);
static DATE_AT_BOOT: AtomicU64 = AtomicU64::new(0);
/// What [`cycles`] said when the tick started.
static CYCLES_AT_BOOT: AtomicU64 = AtomicU64::new(0);

/// Starts the tick. Interrupts arrive once the kernel turns them on.
///
/// # Safety
/// Call once, with interrupts off, after [`crate::trap::init_cpu`] and [`apic::init`].
pub unsafe fn init() {
    DATE_AT_BOOT.store(limine::date_at_boot().unwrap_or(0), Ordering::Relaxed);
    // SAFETY: the caller loaded the IDT, which has gates for all 16 lines. The
    // remaining writes only program the timer and interrupt controllers.
    unsafe {
        interrupts::init(IRQ_BASE);
        interrupts::unmask(TIMER_LINE);

        apic::accept_legacy_interrupts();

        let divisor = (PIT_FREQUENCY + TICKS_PER_SECOND / 2) / TICKS_PER_SECOND;
        let [low, high, ..] = divisor.to_le_bytes();
        outb(PIT_COMMAND, 0x34); // channel 0, both bytes, rate generator
        outb(PIT_CHANNEL_0, low);
        outb(PIT_CHANNEL_0, high);
        CYCLES_AT_BOOT.store(cycles(), Ordering::Relaxed);
    }
}

/// What [`cycles`] said at the last tick, and at the last one that starts a second.
static CYCLES_AT_TICK: AtomicU64 = AtomicU64::new(0);
static CYCLES_AT_SECOND: AtomicU64 = AtomicU64::new(0);
/// How many there are in a tick, going by the last second. Zero in the first one.
static CYCLES_PER_TICK: AtomicU64 = AtomicU64::new(0);

/// The caller must have the kernel's lock.
pub fn on_interrupt() {
    let now = cycles();
    let ticks = TICKS.fetch_add(1, Ordering::Relaxed) + 1;
    CYCLES_AT_TICK.store(now, Ordering::Relaxed);
    if ticks.is_multiple_of(TICKS_PER_SECOND) {
        // Only the last second, because the counter can jump when the computer sleeps.
        let before = CYCLES_AT_SECOND.swap(now, Ordering::Relaxed);
        if before != 0 {
            CYCLES_PER_TICK.store((now - before) / TICKS_PER_SECOND, Ordering::Relaxed);
        }
    }
    interrupts::end(TIMER_LINE);
    if ticks.is_multiple_of(10 * TICKS_PER_SECOND) {
        smp::print_times();
    }
}

/// What [`cycles`] said when the current tick started, and how many there are in one, or 0
/// if that isn't known yet. The caller must have the kernel's lock.
pub fn step() -> [u64; 2] {
    [&CYCLES_AT_TICK, &CYCLES_PER_TICK].map(|value| value.load(Ordering::Relaxed))
}

/// A counter that goes up at a steady rate. Only two values from the same CPU can be
/// compared exactly.
pub fn cycles() -> u64 {
    // SAFETY: every CPU that the kernel supports has this counter.
    unsafe { core::arch::x86_64::_rdtsc() }
}

/// How long a number of [`cycles`] is, going by how many there were since boot. It gets
/// more exact with time.
pub fn microseconds(count: u64) -> u64 {
    let since_boot = cycles().saturating_sub(CYCLES_AT_BOOT.load(Ordering::Relaxed));
    let time = u128::from(clock()) * 1000;
    let result = u128::from(count) * time / u128::from(since_boot.max(1));
    u64::try_from(result).unwrap_or(u64::MAX)
}

const MS_PER_TICK: u64 = 1000 / TICKS_PER_SECOND;
const _: () = assert!(MS_PER_TICK == abi::CLOCK_STEP);

/// Milliseconds since boot.
pub fn clock() -> u64 {
    ticks() * MS_PER_TICK
}

/// When that was, in seconds since 1970, or 0 if nobody knows.
pub fn date_at_boot() -> u64 {
    DATE_AT_BOOT.load(Ordering::Relaxed)
}

/// The tick by which at least this many milliseconds have passed.
pub fn after(milliseconds: u64) -> u64 {
    // The current tick is already partly over.
    let ticks = milliseconds.div_ceil(MS_PER_TICK) + 1;
    TICKS.load(Ordering::Relaxed).saturating_add(ticks)
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// Seconds from the battery-backed clock, as an independent reference for the
/// tick rate. Only changes in the value mean anything, since it may be BCD.
pub fn clock_seconds() -> u8 {
    // SAFETY: selecting and reading a clock register has no memory side effects.
    unsafe {
        outb(0x70, 0);
        inb(0x71)
    }
}
