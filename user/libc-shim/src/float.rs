//! Functions that pass fractions between C and Rust.
//!
//! C passes `double` and `float` in SSE registers. Rust programs on this target
//! don't use those: they compute in software, and pass fractions like integers. So
//! a Rust function with a fraction in its signature gets nonsense from C. The
//! functions that C sees are therefore small pieces of asm, which move the values
//! and call the Rust function. Everything in `math.h` is C code, from musl.

use crate::stdlib;
use core::arch::naked_asm;

/// Defines a function for C that moves values and calls one in Rust.
macro_rules! bridge {
    ($($c:ident = $rust:path: [$($before:literal),*], [$($after:literal),*];)*) => {$(
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        extern "C" fn $c() {
            naked_asm!(
                $($before,)*
                "sub rsp, 8", // calls need it aligned to 16 bytes
                "call {}",
                "add rsp, 8",
                $($after,)*
                "ret",
                sym $rust,
            )
        }
    )*};
}

bridge! {
    // From `stdlib.h`. Rust never calls these, so they can have their real names.
    strtod = stdlib::read_double: [], ["movq xmm0, rax"];
    strtof = stdlib::read_float: [], ["movd xmm0, eax"];
    atof = stdlib::atof: [], ["movq xmm0, rax"];
}

/// Defines a function that takes variable arguments, by handing them as a `va_list`
/// to one that does the same. Rust could take them itself, but not the fractions.
///
/// `$named` is the register that comes after the named arguments, and `$offset` 8
/// times how many there are.
macro_rules! variadic {
    ($($c:ident = $rust:path: $named:literal, $offset:literal;)*) => {$(
        #[unsafe(no_mangle)]
        #[unsafe(naked)]
        extern "C" fn $c() {
            naked_asm!(
                // The `va_list` takes 24 bytes, and the registers 176. The rest is
                // for alignment.
                "sub rsp, 216",
                "mov [rsp + 32], rdi",
                "mov [rsp + 40], rsi",
                "mov [rsp + 48], rdx",
                "mov [rsp + 56], rcx",
                "mov [rsp + 64], r8",
                "mov [rsp + 72], r9",
                "movaps [rsp + 80], xmm0",
                "movaps [rsp + 96], xmm1",
                "movaps [rsp + 112], xmm2",
                "movaps [rsp + 128], xmm3",
                "movaps [rsp + 144], xmm4",
                "movaps [rsp + 160], xmm5",
                "movaps [rsp + 176], xmm6",
                "movaps [rsp + 192], xmm7",
                // Where the next integer and the next fraction are.
                concat!("mov dword ptr [rsp], ", $offset),
                "mov dword ptr [rsp + 4], 48",
                // Arguments that came on the stack, above the return address.
                "lea rax, [rsp + 224]",
                "mov [rsp + 8], rax",
                "lea rax, [rsp + 32]",
                "mov [rsp + 16], rax",
                concat!("mov ", $named, ", rsp"),
                "call {}",
                "add rsp, 216",
                "ret",
                sym $rust,
            )
        }
    )*};
}

variadic! {
    printf = crate::stdio::vprintf: "rsi", 8;
    fprintf = crate::stdio::vfprintf: "rdx", 16;
    dprintf = crate::stdio::vdprintf: "rdx", 16;
    sprintf = crate::stdio::vsprintf: "rdx", 16;
    asprintf = crate::stdio::vasprintf: "rdx", 16;
    snprintf = crate::stdio::vsnprintf: "rcx", 24;
}
