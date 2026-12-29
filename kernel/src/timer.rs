//! The 100 Hz tick, from the legacy timer (PIT) and interrupt controller (PIC).
//! They are simpler than the APIC, and enough for one CPU.

use crate::{
    memory::Memory,
    port::{inb, outb},
    trap::IRQ_BASE,
};
use core::{
    arch::asm,
    sync::atomic::{AtomicU64, Ordering},
};

pub const TICKS_PER_SECOND: u64 = 100;

const PIT_FREQUENCY: u64 = 1_193_182;
const PIT_CHANNEL_0: u16 = 0x40;
const PIT_COMMAND: u16 = 0x43;

const PRIMARY_COMMAND: u16 = 0x20;
const PRIMARY_DATA: u16 = 0x21;
const SECONDARY_COMMAND: u16 = 0xa0;
const SECONDARY_DATA: u16 = 0xa1;
const END_OF_INTERRUPT: u8 = 0x20;

const APIC_BASE_MSR: u32 = 0x1b;
/// The local APIC's LINT0 input, which the legacy controller is wired to.
const APIC_LINT0: usize = 0x350;
/// Pass the interrupt through and take its vector from the legacy controller.
const APIC_EXTERNAL: u32 = 0x700;

static TICKS: AtomicU64 = AtomicU64::new(0);

/// Starts the tick. Interrupts arrive once the kernel turns them on.
///
/// # Safety
/// Call once, with interrupts off, after [`crate::trap::init`].
pub unsafe fn init(memory: &mut Memory) {
    // SAFETY: the caller loaded the IDT, which has gates for all 16 lines. The
    // remaining writes only program the timer and interrupt controllers.
    unsafe {
        // Move the lines off the CPU exception vectors, then unmask line 0.
        outb(PRIMARY_COMMAND, 0x11); // initialise, expect three more bytes
        outb(SECONDARY_COMMAND, 0x11);
        outb(PRIMARY_DATA, IRQ_BASE);
        outb(SECONDARY_DATA, IRQ_BASE + 8);
        outb(PRIMARY_DATA, 1 << 2); // the secondary is on line 2
        outb(SECONDARY_DATA, 2);
        outb(PRIMARY_DATA, 0x01); // 8086 mode
        outb(SECONDARY_DATA, 0x01);
        outb(PRIMARY_DATA, !1);
        outb(SECONDARY_DATA, !0);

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
    let (low, high): (u32, u32);
    // SAFETY: every x86-64 CPU has this register, and reading it is harmless.
    unsafe {
        asm!("rdmsr", in("ecx") APIC_BASE_MSR, out("eax") low, out("edx") high,
             options(nomem, nostack, preserves_flags));
    }
    // The low 12 bits are flags.
    (u64::from(high) << 32 | u64::from(low)) & !0xfff
}

pub fn on_interrupt() {
    TICKS.fetch_add(1, Ordering::Relaxed);
    acknowledge();
}

/// Lets the primary controller deliver the next interrupt.
pub fn acknowledge() {
    // SAFETY: this only tells the controller that the interrupt was handled.
    unsafe { outb(PRIMARY_COMMAND, END_OF_INTERRUPT) };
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
