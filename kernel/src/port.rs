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

/// Writes 32 bits to an I/O port.
///
/// # Safety
/// As for [`outb`].
pub unsafe fn outl(port: u16, value: u32) {
    // SAFETY: the caller vouches for the device's side effects.
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") value,
             options(nostack, preserves_flags));
    }
}

/// Reads 32 bits from an I/O port.
///
/// # Safety
/// As for [`inb`].
pub unsafe fn inl(port: u16) -> u32 {
    let value: u32;
    // SAFETY: the caller vouches for the device's side effects.
    unsafe {
        asm!("in eax, dx", in("dx") port, out("eax") value,
             options(nostack, preserves_flags));
    }
    value
}

/// Reads 32 bits from an I/O port with these values in `eax`, `ebx` and `ecx`, and
/// returns `eax`, `ebx`, `ecx` and `edx`. A hypervisor can use and change them.
///
/// # Safety
/// As for [`inb`], and the same goes for the hypervisor.
pub unsafe fn exchange(port: u16, [mut a, b, mut c]: [u32; 3]) -> [u32; 4] {
    let mut b = u64::from(b);
    let mut d = u32::from(port);
    // SAFETY: the caller vouches for the side effects. Compilers reserve `rbx`, so
    // it's put back. QEMU cuts off the upper halves of `rsi` and `rdi`.
    unsafe {
        asm!("xchg {b}, rbx", "in eax, dx", "xchg {b}, rbx",
             b = inout(reg) b, inout("eax") a, inout("ecx") c, inout("edx") d,
             out("rsi") _, out("rdi") _,
             options(nostack, preserves_flags));
    }
    [a, b as u32, c, d]
}
