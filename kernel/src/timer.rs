//! The 100 Hz tick, from the legacy timer (PIT) and interrupt controller (PIC).
//! They are simpler than the APIC, and enough for one CPU.

use crate::{
    cpu, interrupts, limine,
    memory::Memory,
    port::{inb, outb},
    trap::IRQ_BASE,
};
use core::sync::atomic::{AtomicU64, Ordering};

pub const TICKS_PER_SECOND: u64 = 100;

const PIT_FREQUENCY: u64 = 1_193_182;
const PIT_CHANNEL_0: u16 = 0x40;
const PIT_COMMAND: u16 = 0x43;

const TIMER_LINE: u16 = 0;

const APIC_BASE_MSR: u32 = 0x1b;
/// The local APIC's LINT0 input, which the legacy controller is wired to.
const APIC_LINT0: usize = 0x350;
/// Pass the interrupt through and take its vector from the legacy controller.
const APIC_EXTERNAL: u32 = 0x700;

static TICKS: AtomicU64 = AtomicU64::new(0);
static DATE_AT_BOOT: AtomicU64 = AtomicU64::new(0);

/// Starts the tick. Interrupts arrive once the kernel turns them on.
///
/// # Safety
/// Call once, with interrupts off, after [`crate::trap::init`].
pub unsafe fn init(memory: &mut Memory) {
    DATE_AT_BOOT.store(limine::date_at_boot().unwrap_or(0), Ordering::Relaxed);
    // SAFETY: the caller loaded the IDT, which has gates for all 16 lines. The
    // remaining writes only program the timer and interrupt controllers.
    unsafe {
        interrupts::init(IRQ_BASE);
        interrupts::unmask(TIMER_LINE);

        // Limine leaves this input masked.
        let apic = memory.map_device(apic_base());
        apic.byte_add(APIC_LINT0).write_volatile(APIC_EXTERNAL);

        let divisor = (PIT_FREQUENCY + TICKS_PER_SECOND / 2) / TICKS_PER_SECOND;
        let [low, high, ..] = divisor.to_le_bytes();
        outb(PIT_COMMAND, 0x34); // channel 0, both bytes, rate generator
        outb(PIT_CHANNEL_0, low);
        outb(PIT_CHANNEL_0, high);
    }
}

/// The physical address of the local APIC's registers.
fn apic_base() -> u64 {
    // SAFETY: every x86-64 CPU has this register. The low 12 bits are flags.
    unsafe { cpu::read_msr(APIC_BASE_MSR) & !0xfff }
}

pub fn on_interrupt() {
    TICKS.fetch_add(1, Ordering::Relaxed);
    interrupts::end(TIMER_LINE);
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
