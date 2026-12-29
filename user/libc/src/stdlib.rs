//! `stdlib.h`, except for memory.

use crate::{
    Local,
    heap::{free, malloc},
    stdio, threads,
};
use alloc::vec::Vec;
use core::{
    ffi::c_void,
    ptr::{self, null},
};

/// What a program wants to do at its end.
enum AtExit {
    Plain(extern "C" fn()),
    /// C++ destroys its global variables with these.
    With(unsafe extern "C" fn(*mut c_void), *mut c_void),
}

static AT_EXIT: Local<Vec<AtExit>> = Local::new(Vec::new());

fn add_at_exit(new: AtExit) -> i32 {
    AT_EXIT.with(|all| {
        if all.try_reserve(1).is_err() {
            return -1;
        }
        all.push(new);
        0
    })
}

/// Only [`exit`] calls these. A program that returns from its `main` in Rust just
/// ends.
#[unsafe(no_mangle)]
extern "C" fn atexit(function: extern "C" fn()) -> i32 {
    add_at_exit(AtExit::Plain(function))
}

/// Part of the interface that C++ compilers agree on. The last argument says which
/// library asks, and there is only one here.
///
/// # Safety
/// The function must take this argument, once, at any later time.
#[unsafe(no_mangle)]
unsafe extern "C" fn __cxa_atexit(
    function: unsafe extern "C" fn(*mut c_void),
    argument: *mut c_void,
    _library: *mut c_void,
) -> i32 {
    add_at_exit(AtExit::With(function, argument))
}

#[unsafe(no_mangle)]
pub extern "C" fn exit(code: i32) -> ! {
    // That one must not run what the parent wants to do at its end.
    crate::vfork::end_child(crate::vfork::SOMEONE);
    // The last one goes first, and may add more.
    while let Some(last) = AT_EXIT.with(Vec::pop) {
        match last {
            AtExit::Plain(function) => function(),
            // SAFETY: the caller of `__cxa_atexit` guarantees it.
            AtExit::With(function, argument) => unsafe { function(argument) },
        }
    }
    stdio::flush_all();
    threads::end_program(code as u64)
}

#[unsafe(no_mangle)]
extern "C" fn abs(number: i32) -> i32 {
    number.wrapping_abs()
}

/// Handlers for this make no difference. It just ends the program, with the code that a shell
/// on Linux shows.
#[unsafe(no_mangle)]
pub extern "C" fn abort() -> ! {
    threads::end_program(134)
}

/// What code from a compiler with stack protection calls when a function wrote past the end of
/// one of its arrays.
#[unsafe(no_mangle)]
extern "C" fn __stack_chk_fail() -> ! {
    crate::posix::output(b"a function wrote past the end of an array on its stack\n");
    abort()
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
extern "C" fn labs(number: i64) -> i64 {
    number.wrapping_abs()
}

#[unsafe(no_mangle)]
extern "C" fn llabs(number: i64) -> i64 {
    number.wrapping_abs()
}
