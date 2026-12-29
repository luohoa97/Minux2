//! The part of libffi that libwayland needs: calling a function whose parameters are
//! only known when the program runs, if they are all integers or pointers.
//!
//! In C's calling convention for x86-64, each of those takes one register or eight
//! bytes on the stack, and the caller cleans up. So a call can pass more than the
//! function takes.

use core::{array, ffi::c_void, slice};

/// More than any Wayland message has, with the two that libwayland adds.
const MAX_ARGUMENTS: usize = 22;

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

const fn integer(size: usize) -> Type {
    Type {
        size,
        alignment: size as u16,
        kind: 0,
        elements: core::ptr::null(),
    }
}

#[unsafe(no_mangle)]
static ffi_type_void: Type = integer(1);
#[unsafe(no_mangle)]
static ffi_type_uint32: Type = integer(4);
#[unsafe(no_mangle)]
static ffi_type_sint32: Type = integer(4);
#[unsafe(no_mangle)]
static ffi_type_pointer: Type = integer(8);

/// `ffi_cif`.
#[repr(C)]
struct Signature {
    count: u32,
    types: *const *const Type,
}

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn ffi_prep_cif(
    result: *mut Signature,
    _convention: i32,
    count: u32,
    _returns: *const Type,
    types: *const *const Type,
) -> i32 {
    const FFI_BAD_ABI: i32 = 2;
    if count as usize > MAX_ARGUMENTS {
        return FFI_BAD_ABI;
    }
    // SAFETY: the caller guarantees it.
    unsafe { result.write(Signature { count, types }) };
    0
}

type Function = unsafe extern "C" fn(
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
    u64,
);

/// Whatever the function returns is lost.
///
/// # Safety
/// The function must have exactly these parameters, and there must be a value for each.
#[unsafe(no_mangle)]
unsafe extern "C" fn ffi_call(
    signature: *const Signature,
    function: *const c_void,
    _result: *mut c_void,
    values: *const *const c_void,
) {
    // SAFETY: the caller guarantees it for all of these.
    let (types, values) = unsafe {
        let Signature { count, types } = signature.read();
        let count = count as usize;
        if count == 0 {
            (&[][..], &[][..])
        } else {
            (
                slice::from_raw_parts(types, count),
                slice::from_raw_parts(values, count),
            )
        }
    };
    let a: [u64; MAX_ARGUMENTS] = array::from_fn(|i| {
        let (Some(kind), Some(value)) = (types.get(i), values.get(i)) else {
            return 0;
        };
        // SAFETY: as above.
        unsafe {
            match (**kind).size {
                4 => value.cast::<u32>().read().into(),
                _ => value.cast::<u64>().read(),
            }
        }
    });
    // SAFETY: see the top of this file.
    unsafe {
        let function: Function = core::mem::transmute(function);
        function(
            a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8], a[9], a[10], a[11], a[12], a[13],
            a[14], a[15], a[16], a[17], a[18], a[19], a[20], a[21],
        );
    }
}
