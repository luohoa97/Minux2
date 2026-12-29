//! The part of libffi that libwayland and GLib need: calling a function whose parameters
//! are only known when the program runs, if they are all numbers or pointers.
//!
//! In C's calling convention for x86-64, the first six integers and the first eight
//! fractions go into registers, and the rest onto the stack, each in eight bytes. The
//! caller cleans up.

use alloc::vec::Vec;
use core::{arch::naked_asm, ffi::c_void};

/// `ffi_type`.
#[repr(C)]
pub struct Type {
    size: usize,
    alignment: u16,
    kind: u16,
    elements: *const c_void,
}

// SAFETY: nothing changes it.
unsafe impl Sync for Type {}

const UNSIGNED: u16 = 0;
const SIGNED: u16 = 1;
const FRACTION: u16 = 2;
const NOTHING: u16 = 3;

const fn simple(size: usize, kind: u16) -> Type {
    Type {
        size,
        alignment: size as u16,
        kind,
        elements: core::ptr::null(),
    }
}

macro_rules! types {
    ($($name:ident: $size:literal, $kind:ident;)*) => {$(
        #[unsafe(no_mangle)]
        static $name: Type = simple($size, $kind);
    )*};
}

types! {
    ffi_type_void: 1, NOTHING;
    ffi_type_uint8: 1, UNSIGNED;
    ffi_type_sint8: 1, SIGNED;
    ffi_type_uint16: 2, UNSIGNED;
    ffi_type_sint16: 2, SIGNED;
    ffi_type_uint32: 4, UNSIGNED;
    ffi_type_sint32: 4, SIGNED;
    ffi_type_uint64: 8, UNSIGNED;
    ffi_type_sint64: 8, SIGNED;
    ffi_type_pointer: 8, UNSIGNED;
    ffi_type_float: 4, FRACTION;
    ffi_type_double: 8, FRACTION;
}

impl Type {
    /// Reads a value as a register has it.
    ///
    /// # Safety
    /// There must be such a value.
    unsafe fn read(&self, value: *const c_void) -> u64 {
        // SAFETY: the caller guarantees it.
        unsafe {
            match (self.size, self.kind) {
                (1, SIGNED) => value.cast::<i8>().read() as u64,
                (1, _) => value.cast::<u8>().read().into(),
                (2, SIGNED) => value.cast::<i16>().read() as u64,
                (2, _) => value.cast::<u16>().read().into(),
                (4, SIGNED) => value.cast::<i32>().read() as u64,
                (4, _) => value.cast::<u32>().read().into(),
                _ => value.cast::<u64>().read(),
            }
        }
    }
}

/// `ffi_cif`.
#[repr(C)]
struct Signature {
    count: u32,
    types: *const *const Type,
    returns: *const Type,
}

/// # Safety
/// `result` must be valid for a write, and the types for as long as it's used.
#[unsafe(no_mangle)]
unsafe extern "C" fn ffi_prep_cif(
    result: *mut Signature,
    _convention: i32,
    count: u32,
    returns: *const Type,
    types: *const *const Type,
) -> i32 {
    let signature = Signature {
        count,
        types,
        returns,
    };
    // SAFETY: the caller guarantees it.
    unsafe { result.write(signature) };
    0
}

const INTEGERS: usize = 6;
const FRACTIONS: usize = 8;

/// What goes into registers, and what comes back in them.
#[repr(C)]
struct Registers {
    integers: [u64; INTEGERS],
    fractions: [u64; FRACTIONS],
    integer: u64,
    fraction: u64,
}

/// Calls the function with these registers, and an even number of words on the stack.
#[unsafe(naked)]
unsafe extern "C" fn call(
    registers: *mut Registers,
    function: *const c_void,
    stack: *const u64,
    words: usize,
) {
    naked_asm!(
        "push rbp",
        "mov rbp, rsp",
        "push rbx",
        "push rbx", // to keep the stack aligned
        "mov rbx, rdi",
        "mov r11, rsi",
        "2:",
        "test rcx, rcx",
        "jz 3f",
        "push qword ptr [rdx + 8 * rcx - 8]",
        "dec rcx",
        "jmp 2b",
        "3:",
        "movq xmm0, qword ptr [rbx + 48]",
        "movq xmm1, qword ptr [rbx + 56]",
        "movq xmm2, qword ptr [rbx + 64]",
        "movq xmm3, qword ptr [rbx + 72]",
        "movq xmm4, qword ptr [rbx + 80]",
        "movq xmm5, qword ptr [rbx + 88]",
        "movq xmm6, qword ptr [rbx + 96]",
        "movq xmm7, qword ptr [rbx + 104]",
        "mov rdi, qword ptr [rbx]",
        "mov rsi, qword ptr [rbx + 8]",
        "mov rdx, qword ptr [rbx + 16]",
        "mov rcx, qword ptr [rbx + 24]",
        "mov r8, qword ptr [rbx + 32]",
        "mov r9, qword ptr [rbx + 40]",
        "mov eax, 8", // for functions like printf: how many registers have fractions
        "call r11",
        "mov qword ptr [rbx + 112], rax",
        "movq qword ptr [rbx + 120], xmm0",
        "mov rbx, qword ptr [rbp - 8]",
        "leave",
        "ret",
    )
}

/// Small results take up a whole word, as in libffi.
///
/// # Safety
/// The function must have exactly these parameters, and there must be a value for each.
/// `result` must have room for what it returns, and for at least a word if that's an
/// integer.
#[unsafe(no_mangle)]
unsafe extern "C" fn ffi_call(
    signature: *const Signature,
    function: *const c_void,
    result: *mut c_void,
    values: *const *const c_void,
) {
    let mut registers = Registers {
        integers: [0; INTEGERS],
        fractions: [0; FRACTIONS],
        integer: 0,
        fraction: 0,
    };
    let (mut integers, mut fractions) = (0, 0);
    let mut stack = Vec::new();
    // SAFETY: the caller guarantees it for all of these.
    let returns = unsafe {
        let signature = &*signature;
        for i in 0..signature.count as usize {
            let kind = &**signature.types.add(i);
            let value = kind.read(*values.add(i));
            let (place, used) = if kind.kind == FRACTION {
                (&mut registers.fractions[..], &mut fractions)
            } else {
                (&mut registers.integers[..], &mut integers)
            };
            match place.get_mut(*used) {
                Some(place) => {
                    *place = value;
                    *used += 1;
                }
                None => stack.push(value),
            }
        }
        &*signature.returns
    };
    if stack.len() % 2 == 1 {
        stack.push(0);
    }
    // SAFETY: the caller guarantees the function, and the rest is there.
    unsafe { call(&mut registers, function, stack.as_ptr(), stack.len()) };
    if result.is_null() || returns.kind == NOTHING {
        return;
    }
    // SAFETY: the caller guarantees the room.
    unsafe {
        match (returns.kind, returns.size) {
            (FRACTION, 4) => result.cast::<u32>().write(registers.fraction as u32),
            (FRACTION, _) => result.cast::<u64>().write(registers.fraction),
            // What is above a small integer in the register can be anything.
            _ => result
                .cast::<u64>()
                .write(returns.read((&raw const registers.integer).cast())),
        }
    }
}
