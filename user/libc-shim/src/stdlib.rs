//! `stdlib.h`, except for memory.

use crate::{
    Local,
    heap::{free, malloc},
    posix::{EINVAL, set_errno},
    stdio,
};
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::{self, null, null_mut},
};
use libc_core::number::{self, Integer};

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
    stdio::flush_all();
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

/// Reads an integer after any spaces, and stores where it ends.
///
/// # Safety
/// `text` must be a C string, and `end` null or valid for a write.
unsafe fn read_integer(text: *const c_char, end: *mut *const c_char, base: i32) -> Option<Integer> {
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
    if number.is_none() && !matches!(base, 0 | 2..=36) {
        set_errno(EINVAL);
    }
    number
}

/// # Safety
/// `text` must be a C string, and `end` null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn strtol(text: *const c_char, end: *mut *const c_char, base: i32) -> i64 {
    // SAFETY: the caller guarantees it.
    let Some(number) = (unsafe { read_integer(text, end, base) }) else {
        return 0;
    };
    let value = number.signed();
    if value.unsigned_abs() != number.size || number.too_large {
        set_errno(ERANGE);
    }
    value
}

/// # Safety
/// As for [`strtol`].
#[unsafe(no_mangle)]
unsafe extern "C" fn strtoul(text: *const c_char, end: *mut *const c_char, base: i32) -> u64 {
    // SAFETY: the caller guarantees it.
    let Some(number) = (unsafe { read_integer(text, end, base) }) else {
        return 0;
    };
    if number.too_large {
        set_errno(ERANGE);
    }
    number.unsigned()
}

/// # Safety
/// As for [`strtol`].
#[unsafe(no_mangle)]
unsafe extern "C" fn strtoll(text: *const c_char, end: *mut *const c_char, base: i32) -> i64 {
    // SAFETY: the caller guarantees it.
    unsafe { strtol(text, end, base) }
}

/// # Safety
/// As for [`strtol`].
#[unsafe(no_mangle)]
unsafe extern "C" fn strtoull(text: *const c_char, end: *mut *const c_char, base: i32) -> u64 {
    // SAFETY: the caller guarantees it.
    unsafe { strtoul(text, end, base) }
}

/// # Safety
/// `text` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn atol(text: *const c_char) -> i64 {
    // SAFETY: the caller guarantees it.
    unsafe { strtol(text, null_mut(), 10) }
}

/// # Safety
/// `text` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn atoi(text: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { strtol(text, null_mut(), 10) as i32 }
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
    unsafe { read_double(text, null_mut()) }
}

/// There are no signals, so this just ends the program, with the code that a shell
/// on Linux shows.
#[unsafe(no_mangle)]
pub extern "C" fn abort() -> ! {
    rt::exit(134)
}

// Sorting and searching.

type Compare = unsafe extern "C" fn(*const c_void, *const c_void) -> i32;

/// Keeps the order of what is equal, which C doesn't ask for, but programs rely on.
///
/// # Safety
/// `items` must have `count` items of `size` bytes, which `compare` can compare.
#[unsafe(no_mangle)]
unsafe extern "C" fn qsort(items: *mut u8, count: usize, size: usize, compare: Compare) {
    if count < 2 || size == 0 {
        return;
    }
    let spare = malloc(count * size);
    assert!(!spare.is_null(), "no memory to sort");
    // SAFETY: the caller guarantees it, and `spare` has as much room.
    unsafe {
        let (mut from, mut to) = (items, spare);
        let mut width = 1;
        while width < count {
            // Merges pairs of sorted parts.
            for start in (0..count).step_by(2 * width) {
                let middle = (start + width).min(count);
                let end = (start + 2 * width).min(count);
                let (mut left, mut right) = (start, middle);
                for place in start..end {
                    let takes_left = left < middle
                        && (right == end
                            || compare(
                                from.add(left * size).cast(),
                                from.add(right * size).cast(),
                            ) <= 0);
                    let next = if takes_left { &mut left } else { &mut right };
                    let item = from.add(*next * size);
                    ptr::copy_nonoverlapping(item, to.add(place * size), size);
                    *next += 1;
                }
            }
            (from, to) = (to, from);
            width *= 2;
        }
        if from != items {
            ptr::copy_nonoverlapping(from, items, count * size);
        }
        free(spare);
    }
}

/// # Safety
/// As for [`qsort`], and the items must be sorted.
#[unsafe(no_mangle)]
unsafe extern "C" fn bsearch(
    key: *const c_void,
    items: *const u8,
    count: usize,
    size: usize,
    compare: Compare,
) -> *const u8 {
    let (mut start, mut end) = (0, count);
    while start < end {
        let middle = start + (end - start) / 2;
        let item = items.wrapping_add(middle * size);
        // SAFETY: the caller guarantees it.
        match unsafe { compare(key, item.cast()) } {
            0 => return item,
            order if order < 0 => end = middle,
            _ => start = middle + 1,
        }
    }
    null()
}

/// The state of [`rand`], which isn't good enough for secrets.
static RANDOM: Local<u64> = Local::new(1);

#[unsafe(no_mangle)]
extern "C" fn srand(seed: u32) {
    RANDOM.with(|state| *state = seed.into());
}

#[unsafe(no_mangle)]
extern "C" fn rand() -> i32 {
    RANDOM.with(|state| {
        *state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (*state >> 33) as i32
    })
}

#[unsafe(no_mangle)]
extern "C" fn srandom(seed: u32) {
    srand(seed);
}

#[unsafe(no_mangle)]
extern "C" fn random() -> i64 {
    rand().into()
}

#[unsafe(no_mangle)]
extern "C" fn labs(number: i64) -> i64 {
    number.wrapping_abs()
}

#[unsafe(no_mangle)]
extern "C" fn llabs(number: i64) -> i64 {
    number.wrapping_abs()
}
