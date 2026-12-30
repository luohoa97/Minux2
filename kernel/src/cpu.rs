//! CPU features and model-specific registers.

use crate::{gdt, trap};
use core::arch::{asm, x86_64};

const EFER: u32 = 0xc000_0080;
const SYSCALL_SEGMENTS: u32 = 0xc000_0081;
const SYSCALL_ENTRY: u32 = 0xc000_0082;
const SYSCALL_CLEAR_FLAGS: u32 = 0xc000_0084;
const FS_BASE: u32 = 0xc000_0100;
const KERNEL_GS_BASE: u32 = 0xc000_0102;

const EFER_SYSCALL: u64 = 1 << 0;

/// Trap, interrupt, direction, I/O privilege, nested task and alignment check.
/// Userspace may set most of these, and the kernel must start without them.
const FLAGS_TO_CLEAR: u64 = 1 << 8 | 1 << 9 | 1 << 10 | 3 << 12 | 1 << 14 | ALIGNMENT_CHECK;
/// In the kernel, this flag turns SMAP off instead.
pub const ALIGNMENT_CHECK: u64 = 1 << 18;

const CR0_MONITOR_FPU: u64 = 1 << 1;
const CR0_EMULATE_FPU: u64 = 1 << 2;
const CR4_FXSAVE: u64 = 1 << 9;
const CR4_SSE_EXCEPTIONS: u64 = 1 << 10;
/// Supervisor-mode execution and access prevention: ring 0 faults when it
/// executes or touches user pages.
const CR4_SMEP: u64 = 1 << 20;
const CR4_SMAP: u64 = 1 << 21;

/// Sets the CPU up for userspace: syscalls, SSE and, where the CPU has them,
/// protections against the kernel using user pages by accident.
///
/// # Safety
/// Call once on each CPU, after [`gdt::init`] and [`trap::init_cpu`].
pub unsafe fn init() {
    let features = if x86_64::__cpuid(0).eax >= 7 {
        x86_64::__cpuid_count(7, 0).ebx
    } else {
        0
    };
    let mut cr4 = CR4_FXSAVE | CR4_SSE_EXCEPTIONS;
    if features & 1 << 7 != 0 {
        cr4 |= CR4_SMEP;
    }
    if features & 1 << 20 != 0 {
        cr4 |= CR4_SMAP;
    }
    // SAFETY: the kernel maps nothing as a user page that it uses itself, and
    // doesn't use SSE. The syscall entry is a valid stub, and the segments
    // match the GDT.
    unsafe {
        asm!(
            "mov {0}, cr0",
            "and {0}, {keep}",
            "or {0}, {set}",
            "mov cr0, {0}",
            "mov {0}, cr4",
            "or {0}, {cr4}",
            "mov cr4, {0}",
            out(reg) _,
            keep = const !CR0_EMULATE_FPU as i32,
            set = const CR0_MONITOR_FPU as i32,
            cr4 = in(reg) cr4,
            options(nomem, nostack),
        );
        // The CPU loads the kernel's stack segment as code plus 8. The upper
        // half is for `sysret`, which the kernel doesn't use.
        write_msr(SYSCALL_SEGMENTS, u64::from(gdt::KERNEL_CODE) << 32);
        write_msr(SYSCALL_ENTRY, trap::syscall_entry());
        write_msr(SYSCALL_CLEAR_FLAGS, FLAGS_TO_CLEAR);
        write_msr(EFER, read_msr(EFER) | EFER_SYSCALL);
    }
}

/// Reads a model-specific register.
///
/// # Safety
/// The CPU must have the register.
pub unsafe fn read_msr(register: u32) -> u64 {
    let (low, high): (u32, u32);
    // SAFETY: the caller guarantees that the register exists.
    unsafe {
        asm!("rdmsr", in("ecx") register, out("eax") low, out("edx") high,
             options(nomem, nostack, preserves_flags));
    }
    u64::from(high) << 32 | u64::from(low)
}

/// Writes a model-specific register.
///
/// # Safety
/// The CPU must have the register, and the value must not break the kernel.
unsafe fn write_msr(register: u32, value: u64) {
    // SAFETY: the caller vouches for the register and the value.
    unsafe {
        asm!("wrmsr", in("ecx") register, in("eax") value as u32, in("edx") (value >> 32) as u32,
             options(nostack, preserves_flags));
    }
}

/// A thread's x87 and SSE registers.
#[repr(C, align(16))]
pub struct FpuState([u8; 512]);

impl FpuState {
    /// The state a program starts with: all registers zero, all floating-point
    /// exceptions masked.
    pub const fn new() -> Self {
        let mut bytes = [0; 512];
        [bytes[0], bytes[1]] = 0x037f_u16.to_le_bytes(); // x87 control word
        [bytes[24], bytes[25]] = 0x1f80_u16.to_le_bytes(); // SSE control word
        Self(bytes)
    }

    /// Stores the CPU's current state here.
    pub fn save(&mut self) {
        // SAFETY: `init` turned the instruction on, and this is 512 aligned bytes.
        unsafe { x86_64::_fxsave64(self.0.as_mut_ptr()) };
    }

    /// Loads this state into the CPU.
    pub fn restore(&self) {
        // SAFETY: as above, and every state comes from `new` or `save`, so the
        // CPU accepts it.
        unsafe { x86_64::_fxrstor64(self.0.as_ptr()) };
    }
}

/// Sets where the `fs` segment starts for userspace. The kernel doesn't use it.
/// The address must be canonical.
pub fn set_thread_pointer(address: u64) {
    // SAFETY: every 64-bit CPU has the register, and the caller made sure that
    // the CPU accepts the address.
    unsafe { write_msr(FS_BASE, address) };
}

/// Sets where the `gs` segment starts between a pair of `swapgs`.
pub fn set_kernel_gs(address: u64) {
    // SAFETY: every 64-bit CPU has the register, and only the syscall entry uses it.
    unsafe { write_msr(KERNEL_GS_BASE, address) };
}

/// Clears the segment registers userspace can set, so that one program can't
/// see what another left there. This can change the `fs` base, so set that
/// afterwards.
pub fn clear_user_segments() {
    // SAFETY: 64-bit code doesn't use these, and null is always valid.
    unsafe {
        asm!("mov ds, {0:x}", "mov es, {0:x}", "mov fs, {0:x}", "mov gs, {0:x}",
             in(reg) 0u32, options(nostack, preserves_flags));
    }
}
