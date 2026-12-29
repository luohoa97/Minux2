//! `scanf`: widths and `*` with `d i u o x X c s n %`. Fractions and sets of
//! characters don't work.

use crate::number::{integer, is_space, spaces};
use core::ffi::{CStr, VaList};

/// How large the variable for a number is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Size {
    Byte,
    Short,
    Int,
    Long,
}

/// Reads the text like `sscanf`. Returns how many variables got a value, or -1 if
/// the text ended before the first.
///
/// # Safety
/// The arguments must match the format, as in C.
pub unsafe fn scan(text: &[u8], format: &CStr, arguments: &mut VaList) -> i32 {
    let mut left = text;
    let mut format = format.to_bytes();
    let mut done = 0;
    let ended = |done| if done == 0 { -1 } else { done };
    while let Some((&byte, rest)) = format.split_first() {
        format = rest;
        if is_space(byte) {
            left = &left[spaces(left)..];
            continue;
        }
        if byte != b'%' {
            match left.split_first() {
                None => return ended(done),
                Some((first, rest)) if *first == byte => left = rest,
                Some(_) => return done,
            }
            continue;
        }
        let mut next = || {
            let (first, rest) = format.split_first()?;
            format = rest;
            Some(*first)
        };
        let Some(mut kind) = next() else { return done };
        let skip = kind == b'*';
        if skip {
            kind = next().unwrap_or(0);
        }
        let mut width = 0_usize;
        while kind.is_ascii_digit() {
            width = width
                .saturating_mul(10)
                .saturating_add((kind - b'0').into());
            kind = next().unwrap_or(0);
        }
        let mut size = Size::Int;
        loop {
            size = match kind {
                b'h' if size == Size::Short => Size::Byte,
                b'h' => Size::Short,
                b'l' | b'z' | b'j' | b't' => Size::Long,
                _ => break,
            };
            kind = next().unwrap_or(0);
        }
        if !matches!(kind, b'c' | b'n') {
            left = &left[spaces(left)..];
        }
        if left.is_empty() && kind != b'n' {
            return ended(done);
        }
        let limit = |default: usize| if width == 0 { default } else { width };
        let within = &left[..left.len().min(limit(usize::MAX))];
        let base = match kind {
            b'd' | b'u' => 10,
            b'i' => 0,
            b'o' => 8,
            b'x' | b'X' | b'p' => 16,
            b'%' => {
                if left[0] != b'%' {
                    return done;
                }
                left = &left[1..];
                continue;
            }
            b'n' => {
                if !skip {
                    let read = (text.len() - left.len()) as u64;
                    // SAFETY: the caller guarantees a variable of this size.
                    unsafe { store(arguments, size, read) };
                }
                continue;
            }
            b's' | b'c' => {
                let length = match kind {
                    b's' => within.iter().take_while(|b| !is_space(**b)).count(),
                    _ if left.len() < limit(1) => return ended(done),
                    _ => limit(1),
                };
                if !skip {
                    // SAFETY: the caller guarantees that there is room for the
                    // text, and for the zero after a `%s`.
                    unsafe {
                        let to = arguments.next_arg::<*mut u8>();
                        to.copy_from_nonoverlapping(left.as_ptr(), length);
                        if kind == b's' {
                            to.add(length).write(0);
                        }
                    }
                    done += 1;
                }
                left = &left[length..];
                continue;
            }
            _ => return done,
        };
        let Some(number) = integer(within, base) else {
            return done;
        };
        left = &left[number.length..];
        if !skip {
            let value = match kind {
                b'd' | b'i' => number.signed().cast_unsigned(),
                _ => number.unsigned(),
            };
            // SAFETY: as above.
            unsafe { store(arguments, size, value) };
            done += 1;
        }
    }
    done
}

/// # Safety
/// The next argument must be a pointer to a variable of this size.
unsafe fn store(arguments: &mut VaList, size: Size, value: u64) {
    // SAFETY: the caller guarantees it.
    unsafe {
        match size {
            Size::Byte => arguments.next_arg::<*mut u8>().write(value as u8),
            Size::Short => arguments.next_arg::<*mut u16>().write(value as u16),
            Size::Int => arguments.next_arg::<*mut u32>().write(value as u32),
            Size::Long => arguments.next_arg::<*mut u64>().write(value),
        }
    }
}
