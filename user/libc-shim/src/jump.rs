//! `setjmp` and `longjmp`, which can't be written in Rust. Blood uses them to get
//! out of an exported function after a trap.

use core::arch::naked_asm;

/// Saves the registers that a function must preserve, the stack pointer and the
/// return address. Returns 0 now, and later whatever `_longjmp` says.
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub extern "C" fn _setjmp(_buffer: *mut u64) -> i32 {
    naked_asm!(
        "mov [rdi], rbx",
        "mov [rdi + 8], rbp",
        "mov [rdi + 16], r12",
        "mov [rdi + 24], r13",
        "mov [rdi + 32], r14",
        "mov [rdi + 40], r15",
        "lea rdx, [rsp + 8]", // as it will be after returning
        "mov [rdi + 48], rdx",
        "mov rdx, [rsp]",
        "mov [rdi + 56], rdx",
        "xor eax, eax",
        "ret",
    )
}

/// # Safety
/// The function that called `_setjmp` must not have returned.
#[unsafe(no_mangle)]
#[unsafe(naked)]
pub unsafe extern "C" fn _longjmp(_buffer: *const u64, _value: i32) -> ! {
    naked_asm!(
        "mov eax, esi",
        "cmp eax, 1",
        "adc eax, 0", // 0 becomes 1
        "mov rbx, [rdi]",
        "mov rbp, [rdi + 8]",
        "mov r12, [rdi + 16]",
        "mov r13, [rdi + 24]",
        "mov r14, [rdi + 32]",
        "mov r15, [rdi + 40]",
        "mov rsp, [rdi + 48]",
        "jmp [rdi + 56]",
    )
}

/// The same, since there are no signals.
///
/// # Safety
/// As for [`_longjmp`].
#[unsafe(no_mangle)]
unsafe extern "C" fn longjmp(buffer: *const u64, value: i32) -> ! {
    // SAFETY: passed on to the caller.
    unsafe { _longjmp(buffer, value) }
}
