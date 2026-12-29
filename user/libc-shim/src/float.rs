//! `math.h`, and everything else that C code passes fractions to or gets them from.
//!
//! C passes `double` and `float` in SSE registers. Rust programs on this target
//! don't use those: they compute in software, and pass fractions like integers. So
//! a Rust function with a fraction in its signature gets nonsense from C. The
//! functions that C sees are therefore small pieces of asm, which move the values
//! and call the Rust function.
//!
//! The ones from `math.h` have a different name for the linker, `c_sin` instead of
//! `sin`, which the header takes care of. Rust's own library can have a function
//! with the plain name, and it expects Rust's registers.

use crate::stdlib;
use core::arch::naked_asm;

/// Defines a function for C that moves values and calls one with the same name in
/// [`rust`].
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

/// `double f(double)`
macro_rules! doubles {
    ($($c:ident = $rust:ident;)*) => { bridge! {$(
        $c = rust::$rust: ["movq rdi, xmm0"], ["movq xmm0, rax"];
    )*} };
}

/// `float f(float)`
macro_rules! floats {
    ($($c:ident = $rust:ident;)*) => { bridge! {$(
        $c = rust::$rust: ["movd edi, xmm0"], ["movd xmm0, eax"];
    )*} };
}

/// `double f(double, double)`
macro_rules! double_pairs {
    ($($c:ident = $rust:ident;)*) => { bridge! {$(
        $c = rust::$rust: ["movq rdi, xmm0", "movq rsi, xmm1"], ["movq xmm0, rax"];
    )*} };
}

/// `float f(float, float)`
macro_rules! float_pairs {
    ($($c:ident = $rust:ident;)*) => { bridge! {$(
        $c = rust::$rust: ["movd edi, xmm0", "movd esi, xmm1"], ["movd xmm0, eax"];
    )*} };
}

doubles! {
    c_sin = sin; c_cos = cos; c_tan = tan;
    c_asin = asin; c_acos = acos; c_atan = atan;
    c_sinh = sinh; c_cosh = cosh; c_tanh = tanh;
    c_exp = exp; c_exp2 = exp2; c_expm1 = expm1;
    c_log = log; c_log2 = log2; c_log10 = log10; c_log1p = log1p;
    c_cbrt = cbrt; c_fabs = fabs;
    c_floor = floor; c_ceil = ceil; c_round = round; c_trunc = trunc; c_rint = rint;
}

floats! {
    c_sinf = sinf; c_cosf = cosf; c_tanf = tanf;
    c_asinf = asinf; c_acosf = acosf; c_atanf = atanf;
    c_expf = expf; c_exp2f = exp2f;
    c_logf = logf; c_log2f = log2f; c_log10f = log10f;
    c_cbrtf = cbrtf; c_fabsf = fabsf;
    c_floorf = floorf; c_ceilf = ceilf; c_roundf = roundf; c_truncf = truncf; c_rintf = rintf;
}

double_pairs! {
    c_pow = pow; c_atan2 = atan2; c_fmod = fmod; c_hypot = hypot;
    c_copysign = copysign; c_fmin = fmin; c_fmax = fmax;
}

float_pairs! {
    c_powf = powf; c_atan2f = atan2f; c_fmodf = fmodf; c_hypotf = hypotf;
    c_copysignf = copysignf; c_fminf = fminf; c_fmaxf = fmaxf;
}

bridge! {
    c_lround = rust::lround: ["movq rdi, xmm0"], [];
    c_lrint = rust::lrint: ["movq rdi, xmm0"], [];
    c_lroundf = rust::lroundf: ["movd edi, xmm0"], [];
    c_lrintf = rust::lrintf: ["movd edi, xmm0"], [];
    // The other argument is an integer or a pointer.
    c_ldexp = rust::ldexp: ["mov rsi, rdi", "movq rdi, xmm0"], ["movq xmm0, rax"];
    c_frexp = rust::frexp: ["mov rsi, rdi", "movq rdi, xmm0"], ["movq xmm0, rax"];
    c_modf = rust::modf: ["mov rsi, rdi", "movq rdi, xmm0"], ["movq xmm0, rax"];
    // GCC calls these by their real names instead of a sine and a cosine, and Rust never
    // does.
    sincos = rust::sincos: ["mov rdx, rsi", "mov rsi, rdi", "movq rdi, xmm0"], [];
    sincosf = rust::sincosf: ["mov rdx, rsi", "mov rsi, rdi", "movd edi, xmm0"], [];
    // From `stdlib.h`. Rust never calls these, so they can have their real names.
    strtod = stdlib::read_double: [], ["movq xmm0, rax"];
    strtof = stdlib::read_float: [], ["movd xmm0, eax"];
    atof = stdlib::atof: [], ["movq xmm0, rax"];
}

/// The CPU does these exactly, and much faster than software.
#[unsafe(no_mangle)]
#[unsafe(naked)]
extern "C" fn c_sqrt() {
    naked_asm!("sqrtsd xmm0, xmm0", "ret")
}

#[unsafe(no_mangle)]
#[unsafe(naked)]
extern "C" fn c_sqrtf() {
    naked_asm!("sqrtss xmm0, xmm0", "ret")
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

/// What the functions above call.
mod rust {
    macro_rules! same {
        ($t:ty: $($name:ident)*) => {$(
            pub extern "C" fn $name(x: $t) -> $t {
                libm::$name(x)
            }
        )*};
    }
    macro_rules! same_pairs {
        ($t:ty: $($name:ident)*) => {$(
            pub extern "C" fn $name(x: $t, y: $t) -> $t {
                libm::$name(x, y)
            }
        )*};
    }

    same!(f64: sin cos tan asin acos atan sinh cosh tanh exp exp2 expm1);
    same!(f64: log log2 log10 log1p cbrt fabs floor ceil round trunc rint);
    same!(f32: sinf cosf tanf asinf acosf atanf expf exp2f logf log2f log10f);
    same!(f32: cbrtf fabsf floorf ceilf roundf truncf rintf);
    same_pairs!(f64: pow atan2 fmod hypot copysign fmin fmax);
    same_pairs!(f32: powf atan2f fmodf hypotf copysignf fminf fmaxf);

    pub extern "C" fn lround(x: f64) -> i64 {
        libm::round(x) as i64
    }

    pub extern "C" fn lrint(x: f64) -> i64 {
        libm::rint(x) as i64
    }

    pub extern "C" fn lroundf(x: f32) -> i64 {
        libm::roundf(x) as i64
    }

    pub extern "C" fn lrintf(x: f32) -> i64 {
        libm::rintf(x) as i64
    }

    pub extern "C" fn ldexp(x: f64, power: i32) -> f64 {
        libm::ldexp(x, power)
    }

    /// # Safety
    /// `power` must be valid for a write.
    pub unsafe extern "C" fn frexp(x: f64, power: *mut i32) -> f64 {
        let (fraction, exponent) = libm::frexp(x);
        // SAFETY: the caller guarantees it.
        unsafe { power.write(exponent) };
        fraction
    }

    /// # Safety
    /// `whole` must be valid for a write.
    pub unsafe extern "C" fn modf(x: f64, whole: *mut f64) -> f64 {
        let (fraction, integer) = libm::modf(x);
        // SAFETY: the caller guarantees it.
        unsafe { whole.write(integer) };
        fraction
    }

    /// # Safety
    /// `sin` and `cos` must be valid for a write.
    pub unsafe extern "C" fn sincos(x: f64, sin: *mut f64, cos: *mut f64) {
        // SAFETY: the caller guarantees it.
        unsafe { (*sin, *cos) = libm::sincos(x) };
    }

    /// # Safety
    /// `sin` and `cos` must be valid for a write.
    pub unsafe extern "C" fn sincosf(x: f32, sin: *mut f32, cos: *mut f32) {
        // SAFETY: the caller guarantees it.
        unsafe { (*sin, *cos) = libm::sincosf(x) };
    }
}
