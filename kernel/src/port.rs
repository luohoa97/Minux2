//! x86 port I/O.

use core::arch::asm;

/// Writes one byte to an I/O port.
///
/// # Safety
/// The write must not make a device break memory safety, for example by
/// starting DMA.
pub unsafe fn outb(port: u16, value: u8) {
    // SAFETY: the caller vouches for the device's side effects.
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value,
             options(nostack, preserves_flags));
    }
}

/// Writes 16 bits to an I/O port.
///
/// # Safety
/// As for [`outb`].
pub unsafe fn outw(port: u16, value: u16) {
    // SAFETY: the caller vouches for the device's side effects.
    unsafe {
        asm!("out dx, ax", in("dx") port, in("ax") value,
             options(nostack, preserves_flags));
    }
}

/// Reads 16 bits from an I/O port.
///
/// # Safety
/// As for [`inb`].
pub unsafe fn inw(port: u16) -> u16 {
    let value: u16;
    // SAFETY: the caller vouches for the device's side effects.
    unsafe {
        asm!("in ax, dx", in("dx") port, out("ax") value,
             options(nostack, preserves_flags));
    }
    value
}

/// Reads one byte from an I/O port.
///
/// # Safety
/// The read must not make a device break memory safety.
pub unsafe fn inb(port: u16) -> u8 {
    let value: u8;
    // SAFETY: the caller vouches for the device's side effects.
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value,
             options(nostack, preserves_flags));
    }
    value
}
