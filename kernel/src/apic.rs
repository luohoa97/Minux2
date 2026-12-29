//! The local APIC, which each CPU has for itself. It lets CPUs interrupt each
//! other. Devices still use the legacy controller, which only the first CPU hears.

use crate::{cpu, memory::Memory};
use core::{
    hint,
    sync::atomic::{AtomicPtr, Ordering},
};

const BASE_MSR: u32 = 0x1b;

const END_OF_INTERRUPT: usize = 0xb0;
const SPURIOUS: usize = 0xf0;
const COMMAND: usize = 0x300;
const COMMAND_TARGET: usize = 0x310;
/// The input that the legacy controller is wired to.
const LINT0: usize = 0x350;

const ENABLED: u32 = 1 << 8;
const PENDING: u32 = 1 << 12;
const ASSERT: u32 = 1 << 14;
/// Pass the interrupt through and take its vector from the legacy controller.
const EXTERNAL: u32 = 0x700;

/// Every CPU finds its own registers at the same address.
static REGISTERS: AtomicPtr<u32> = AtomicPtr::new(core::ptr::null_mut());

fn register(offset: usize) -> *mut u32 {
    REGISTERS.load(Ordering::Relaxed).wrapping_byte_add(offset)
}

/// Maps the registers.
///
/// # Safety
/// Call once, before anything else in here.
pub unsafe fn init(memory: &mut Memory) {
    // SAFETY: every x86-64 CPU has this register. The low 12 bits are flags, and the
    // rest is where the bootloader left the APIC, which is on.
    let registers = unsafe { memory.map_device(cpu::read_msr(BASE_MSR) & !0xfff) };
    REGISTERS.store(registers, Ordering::Relaxed);
}

/// Lets this CPU get interrupts from others.
///
/// # Safety
/// The IDT must have gates for `spurious` and for whatever others [`send`].
pub unsafe fn start(spurious: u8) {
    // SAFETY: `init` mapped the registers, and the caller vouches for the vector.
    unsafe { register(SPURIOUS).write_volatile(ENABLED | u32::from(spurious)) };
}

/// Lets this CPU get the interrupts of the legacy controller.
///
/// # Safety
/// The IDT must have gates for them.
pub unsafe fn accept_legacy_interrupts() {
    // SAFETY: `init` mapped the registers. The bootloader leaves this input masked.
    unsafe { register(LINT0).write_volatile(EXTERNAL) };
}

/// Lets the next interrupt from another CPU through.
pub fn end() {
    // SAFETY: `init` mapped the registers, and this only says that it was handled.
    unsafe { register(END_OF_INTERRUPT).write_volatile(0) };
}

/// Interrupts another CPU. `target` is the number of its APIC.
pub fn send(target: u32, vector: u8) {
    // SAFETY: `init` mapped the registers. All CPUs share the IDT, which has gates for
    // every vector that the kernel sends.
    unsafe {
        while register(COMMAND).read_volatile() & PENDING != 0 {
            hint::spin_loop();
        }
        register(COMMAND_TARGET).write_volatile(target << 24);
        // This write sends it.
        register(COMMAND).write_volatile(ASSERT | u32::from(vector));
    }
}
