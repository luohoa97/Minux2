//! `stdlib.h`, except for memory.

use crate::{
    Local,
    posix::{EINVAL, set_errno},
};
use core::ffi::{CStr, c_char};
use libc_core::number;

const ERANGE: i32 = 34;

type AtExit = extern "C" fn();

static AT_EXIT: Local<[Option<AtExit>; 32]> = Local::new([None; 32]);

/// Only [`exit`] calls these. A program that returns from its `main` in Rust just
/// ends.
#[unsafe(no_mangle)]
extern "C" fn atexit(function: AtExit) -> i32 {
    let added = AT_EXIT.with(|all| {
        let free = all.iter_mut().find(|f| f.is_none())?;
        *free = Some(function);
        Some(())
    });
    added.map_or(-1, |()| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn exit(code: i32) -> ! {
    // The last one goes first, and may add more.
    while let Some(function) =
        AT_EXIT.with(|all| all.iter_mut().rev().find_map(|function| function.take()))
    {
        function();
    }
    rt::exit(code as u64)
}

/// There is nothing that could run a command.
#[unsafe(no_mangle)]
extern "C" fn system(command: *const c_char) -> i32 {
    if command.is_null() { 0 } else { -1 }
}

#[unsafe(no_mangle)]
extern "C" fn abs(number: i32) -> i32 {
    number.wrapping_abs()
}

/// # Safety
/// `text` must be a C string, and `end` null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn strtol(text: *const c_char, end: *mut *const c_char, base: i32) -> i64 {
    // SAFETY: the caller guarantees it.
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    let spaces = number::spaces(bytes);
    let number = u32::try_from(base).ok();
    let number = number.and_then(|base| number::integer(&bytes[spaces..], base));
    let read = number.map_or(0, |number| spaces + number.length);
    if !end.is_null() {
        // SAFETY: as above.
        unsafe { end.write(text.add(read)) };
    }
    let Some(number) = number else {
        if !matches!(base, 0 | 2..=36) {
            set_errno(EINVAL);
        }
        return 0;
    };
    let value = number.signed();
    if value.unsigned_abs() != number.size {
        set_errno(ERANGE);
    }
    value
}

/// # Safety
/// `text` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn atoi(text: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { strtol(text, core::ptr::null_mut(), 10) as i32 }
}

/// `strtod`. C can't call this directly, see [`crate::float`]. Only reads decimal
/// numbers.
///
/// # Safety
/// As for [`strtol`].
pub unsafe extern "C" fn read_double(text: *const c_char, end: *mut *const c_char) -> f64 {
    // SAFETY: the caller guarantees it.
    let bytes = unsafe { CStr::from_ptr(text) }.to_bytes();
    let spaces = number::spaces(bytes);
    let (value, length) = match number::fraction(&bytes[spaces..]) {
        Some((value, length)) => (value, spaces + length),
        None => (0.0, 0),
    };
    if !end.is_null() {
        // SAFETY: as above.
        unsafe { end.write(text.add(length)) };
    }
    value
}

/// `strtof`. Rounding twice can make the last bit differ from other systems.
///
/// # Safety
/// As for [`strtol`].
pub unsafe extern "C" fn read_float(text: *const c_char, end: *mut *const c_char) -> f32 {
    // SAFETY: the caller guarantees it.
    unsafe { read_double(text, end) as f32 }
}

/// # Safety
/// `text` must be a C string.
pub unsafe extern "C" fn atof(text: *const c_char) -> f64 {
    // SAFETY: the caller guarantees it.
    unsafe { read_double(text, core::ptr::null_mut()) }
}

/// There are no signals, so this just ends the program, with the code that a shell
/// on Linux shows.
#[unsafe(no_mangle)]
pub extern "C" fn abort() -> ! {
    rt::exit(134)
}
