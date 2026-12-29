//! `string.h`, `strings.h` and `ctype.h`, for ASCII. The compiler's own library
//! already has `memcpy`, `memmove`, `memset`, `memcmp` and `strlen`.

use crate::heap::malloc;
use core::{
    cmp::Ordering,
    ffi::{CStr, c_char},
    ptr::{null, null_mut},
};

/// # Safety
/// `text` must be a C string that stays.
unsafe fn bytes<'a>(text: *const c_char) -> &'a [u8] {
    // SAFETY: the caller guarantees it.
    unsafe { CStr::from_ptr(text) }.to_bytes()
}

/// Compares up to a number of bytes, or up to the end of either.
///
/// # Safety
/// Both must be C strings, or have that many bytes.
unsafe fn compare(
    a: *const c_char,
    b: *const c_char,
    limit: usize,
    change: impl Fn(u8) -> u8,
) -> i32 {
    for i in 0..limit {
        // SAFETY: neither ended before this, or the loop would have.
        let (a, b) = unsafe { (a.add(i).read() as u8, b.add(i).read() as u8) };
        match change(a).cmp(&change(b)) {
            Ordering::Equal if a == 0 => return 0,
            Ordering::Equal => {}
            other => return other as i32,
        }
    }
    0
}

/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn strcmp(a: *const c_char, b: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { compare(a, b, usize::MAX, |c| c) }
}

/// # Safety
/// As for [`compare`].
#[unsafe(no_mangle)]
unsafe extern "C" fn strncmp(a: *const c_char, b: *const c_char, limit: usize) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { compare(a, b, limit, |c| c) }
}

/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn strcasecmp(a: *const c_char, b: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { compare(a, b, usize::MAX, |c| c.to_ascii_lowercase()) }
}

/// # Safety
/// As for [`compare`].
#[unsafe(no_mangle)]
unsafe extern "C" fn strncasecmp(a: *const c_char, b: *const c_char, limit: usize) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { compare(a, b, limit, |c| c.to_ascii_lowercase()) }
}

/// Finds the first of a character. Looking for zero finds the end.
///
/// # Safety
/// `text` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn strchr(text: *const c_char, character: i32) -> *const c_char {
    // SAFETY: the caller guarantees it.
    let mut all = unsafe { CStr::from_ptr(text) }.to_bytes_with_nul().iter();
    let found = all.position(|c| *c == character as u8);
    found.map_or(null(), |at| text.wrapping_add(at))
}

/// The same for the last one.
///
/// # Safety
/// `text` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn strrchr(text: *const c_char, character: i32) -> *const c_char {
    // SAFETY: the caller guarantees it.
    let mut all = unsafe { CStr::from_ptr(text) }.to_bytes_with_nul().iter();
    let found = all.rposition(|c| *c == character as u8);
    found.map_or(null(), |at| text.wrapping_add(at))
}

/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn strstr(text: *const c_char, part: *const c_char) -> *const c_char {
    // SAFETY: the caller guarantees it.
    let (all, part) = unsafe { (bytes(text), bytes(part)) };
    if part.is_empty() {
        return text;
    }
    let found = all.windows(part.len()).position(|window| window == part);
    found.map_or(null(), |at| text.wrapping_add(at))
}

/// Fills up what is left with zeros. If the text is too long, there is none at the
/// end.
///
/// # Safety
/// `from` must be a C string or have `size` bytes, and `to` must have `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn strncpy(to: *mut c_char, from: *const c_char, size: usize) -> *mut c_char {
    let mut ended = false;
    for i in 0..size {
        // SAFETY: the caller guarantees it. This stops reading at the end.
        unsafe {
            let next = if ended { 0 } else { from.add(i).read() };
            ended |= next == 0;
            to.add(i).write(next);
        }
    }
    to
}

/// # Safety
/// `text` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn strdup(text: *const c_char) -> *mut c_char {
    // SAFETY: the caller guarantees it.
    let all = unsafe { CStr::from_ptr(text) }.to_bytes_with_nul();
    let copy = malloc(all.len());
    if copy.is_null() {
        return null_mut();
    }
    // SAFETY: the copy is new, and large enough.
    unsafe { copy.copy_from_nonoverlapping(all.as_ptr(), all.len()) };
    copy.cast()
}

/// Whether a character is a byte that the function says yes to.
fn is(character: i32, f: impl Fn(&u8) -> bool) -> i32 {
    u8::try_from(character).is_ok_and(|c| f(&c)).into()
}

macro_rules! classes {
    ($($name:ident: $f:expr;)*) => {$(
        #[unsafe(no_mangle)]
        extern "C" fn $name(character: i32) -> i32 {
            is(character, $f)
        }
    )*};
}

classes! {
    isalpha: u8::is_ascii_alphabetic;
    isdigit: u8::is_ascii_digit;
    isalnum: u8::is_ascii_alphanumeric;
    isxdigit: u8::is_ascii_hexdigit;
    isupper: u8::is_ascii_uppercase;
    islower: u8::is_ascii_lowercase;
    ispunct: u8::is_ascii_punctuation;
    isspace: |c| libc_core::number::is_space(*c);
    isprint: |c| matches!(c, b' '..=b'~');
}

#[unsafe(no_mangle)]
extern "C" fn toupper(character: i32) -> i32 {
    u8::try_from(character).map_or(character, |c| c.to_ascii_uppercase().into())
}

#[unsafe(no_mangle)]
extern "C" fn tolower(character: i32) -> i32 {
    u8::try_from(character).map_or(character, |c| c.to_ascii_lowercase().into())
}
