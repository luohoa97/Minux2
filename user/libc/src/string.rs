//! `string.h`, `strings.h` and `ctype.h`, for ASCII. The compiler's own library
//! already has `memcpy`, `memmove`, `memset`, `memcmp` and `strlen`.

use crate::{heap::malloc, posix::strerror};
use core::{
    cmp::Ordering,
    ffi::{CStr, c_char},
    ptr::{null, null_mut},
    slice,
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

/// The same, but `A` and `a` are equal.
///
/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn strcasestr(text: *const c_char, part: *const c_char) -> *const c_char {
    // SAFETY: the caller guarantees it.
    let (all, part) = unsafe { (bytes(text), bytes(part)) };
    if part.is_empty() {
        return text;
    }
    let mut windows = all.windows(part.len());
    let found = windows.position(|window| window.eq_ignore_ascii_case(part));
    found.map_or(null(), |at| text.wrapping_add(at))
}

/// Finds some bytes in others.
///
/// # Safety
/// Both must have as many bytes as the lengths say.
#[unsafe(no_mangle)]
unsafe extern "C" fn memmem(
    all: *const u8,
    length: usize,
    part: *const u8,
    part_length: usize,
) -> *const u8 {
    if part_length == 0 {
        return all;
    }
    if length < part_length {
        return null();
    }
    // SAFETY: the caller guarantees it, and neither is empty.
    let (bytes, part) = unsafe {
        (
            slice::from_raw_parts(all, length),
            slice::from_raw_parts(part, part_length),
        )
    };
    let found = bytes.windows(part_length).position(|w| w == part);
    found.map_or(null(), |at| all.wrapping_add(at))
}

/// Texts compare byte by byte, so this only copies as much as fits.
///
/// # Safety
/// `from` must be a C string, and `to` must have `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn strxfrm(to: *mut c_char, from: *const c_char, size: usize) -> usize {
    // SAFETY: the caller guarantees it.
    unsafe {
        let text = CStr::from_ptr(from).to_bytes();
        copy_text(text, to, size);
        text.len()
    }
}

/// Copies as much as fits, with a zero at the end.
///
/// # Safety
/// `to` must have `size` bytes.
unsafe fn copy_text(text: &[u8], to: *mut c_char, size: usize) {
    if size == 0 {
        return;
    }
    let count = text.len().min(size - 1);
    // SAFETY: the caller guarantees the room.
    unsafe {
        to.copy_from_nonoverlapping(text.as_ptr().cast(), count);
        to.add(count).write(0);
    }
}

/// # Safety
/// `to` must have `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn strerror_r(error: i32, to: *mut c_char, size: usize) -> i32 {
    const ERANGE: i32 = 34;
    // SAFETY: it's a C string, and the caller guarantees the rest.
    unsafe {
        let text = CStr::from_ptr(strerror(error)).to_bytes();
        copy_text(text, to, size);
        if text.len() < size { 0 } else { ERANGE }
    }
}

/// The text for a signal.
#[unsafe(no_mangle)]
extern "C" fn strsignal(number: i32) -> *const c_char {
    let text = match number {
        1 => c"Hangup",
        2 => c"Interrupt",
        3 => c"Quit",
        4 => c"Illegal instruction",
        5 => c"Trace/breakpoint trap",
        6 => c"Aborted",
        7 => c"Bus error",
        8 => c"Arithmetic exception",
        9 => c"Killed",
        10 => c"User defined signal 1",
        11 => c"Segmentation fault",
        12 => c"User defined signal 2",
        13 => c"Broken pipe",
        14 => c"Alarm clock",
        15 => c"Terminated",
        17 => c"Child process status",
        18 => c"Continued",
        19 => c"Stopped (signal)",
        20 => c"Stopped",
        21 => c"Stopped (tty input)",
        22 => c"Stopped (tty output)",
        28 => c"Window changed",
        _ => c"Unknown signal",
    };
    text.as_ptr()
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
pub unsafe extern "C" fn strdup(text: *const c_char) -> *mut c_char {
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

/// # Safety
/// `text` must be a C string, or have `limit` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn strnlen(text: *const c_char, limit: usize) -> usize {
    // SAFETY: the caller guarantees it. This stops at the end.
    let ended = (0..limit).find(|at| unsafe { text.add(*at).read() } == 0);
    ended.unwrap_or(limit)
}

/// # Safety
/// As for [`strnlen`].
#[unsafe(no_mangle)]
unsafe extern "C" fn strndup(text: *const c_char, limit: usize) -> *mut c_char {
    // SAFETY: the caller guarantees it.
    let length = unsafe { strnlen(text, limit) };
    let copy = malloc(length + 1).cast::<c_char>();
    if !copy.is_null() {
        // SAFETY: the copy is new, and large enough.
        unsafe {
            copy.copy_from_nonoverlapping(text, length);
            copy.add(length).write(0);
        }
    }
    copy
}

/// Returns the end of the copy.
///
/// # Safety
/// `from` must be a C string, and `to` must have room for it.
#[unsafe(no_mangle)]
unsafe extern "C" fn stpcpy(to: *mut c_char, from: *const c_char) -> *mut c_char {
    // SAFETY: the caller guarantees it.
    unsafe {
        let all = CStr::from_ptr(from).to_bytes_with_nul();
        to.copy_from_nonoverlapping(from, all.len());
        to.add(all.len() - 1)
    }
}

/// # Safety
/// As for [`stpcpy`].
#[unsafe(no_mangle)]
unsafe extern "C" fn strcpy(to: *mut c_char, from: *const c_char) -> *mut c_char {
    // SAFETY: the caller guarantees it.
    unsafe { stpcpy(to, from) };
    to
}

/// # Safety
/// Both must be C strings, and `to` must have room for both together.
#[unsafe(no_mangle)]
unsafe extern "C" fn strcat(to: *mut c_char, from: *const c_char) -> *mut c_char {
    // SAFETY: the caller guarantees it.
    unsafe { stpcpy(to.add(bytes(to).len()), from) };
    to
}

/// How many characters at the start are among some others, or aren't.
///
/// # Safety
/// Both must be C strings.
unsafe fn span(text: *const c_char, of: *const c_char, among: bool) -> usize {
    // SAFETY: the caller guarantees it.
    let (text, of) = unsafe { (bytes(text), bytes(of)) };
    let end = text.iter().position(|c| of.contains(c) != among);
    end.unwrap_or(text.len())
}

/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn strspn(text: *const c_char, of: *const c_char) -> usize {
    // SAFETY: the caller guarantees it.
    unsafe { span(text, of, true) }
}

/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn strcspn(text: *const c_char, of: *const c_char) -> usize {
    // SAFETY: the caller guarantees it.
    unsafe { span(text, of, false) }
}

/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn strpbrk(text: *const c_char, of: *const c_char) -> *const c_char {
    // SAFETY: the caller guarantees it, and this is at most the end.
    unsafe {
        let found = text.add(span(text, of, false));
        if found.read() == 0 { null() } else { found }
    }
}

/// Finds the first of a character, or the end.
///
/// # Safety
/// `text` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn strchrnul(text: *const c_char, character: i32) -> *const c_char {
    // SAFETY: the caller guarantees it.
    let all = unsafe { bytes(text) };
    let found = all.iter().position(|c| *c == character as u8);
    text.wrapping_add(found.unwrap_or(all.len()))
}

/// Cuts off the next part between separators. `rest` keeps what comes after.
///
/// # Safety
/// `text` must be null or a C string, `of` a C string, and `rest` valid. With null,
/// `rest` must be from the last call.
#[unsafe(no_mangle)]
unsafe extern "C" fn strtok_r(
    text: *mut c_char,
    of: *const c_char,
    rest: *mut *mut c_char,
) -> *mut c_char {
    // SAFETY: the caller guarantees it, and all of this stays inside the text.
    unsafe {
        let text = if text.is_null() { rest.read() } else { text };
        let start = text.add(strspn(text, of));
        let end = start.add(strcspn(start, of));
        if start == end {
            rest.write(end);
            return null_mut();
        }
        if end.read() == 0 {
            rest.write(end);
        } else {
            end.write(0);
            rest.write(end.add(1));
        }
        start
    }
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
    isspace: |c| matches!(c, b' ' | b'\t'..=b'\r');
    isprint: |c| matches!(c, b' '..=b'~');
    isgraph: u8::is_ascii_graphic;
    iscntrl: u8::is_ascii_control;
    isblank: |c| matches!(c, b' ' | b'\t');
}

#[unsafe(no_mangle)]
extern "C" fn toupper(character: i32) -> i32 {
    u8::try_from(character).map_or(character, |c| c.to_ascii_uppercase().into())
}

#[unsafe(no_mangle)]
extern "C" fn tolower(character: i32) -> i32 {
    u8::try_from(character).map_or(character, |c| c.to_ascii_lowercase().into())
}
