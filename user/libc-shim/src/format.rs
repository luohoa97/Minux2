//! The part of `printf` that Blood's messages need: `%s`, `%.*s`, `%c`, `%%`,
//! `%p`, and integers with `d`, `i`, `u` or `x`. No widths, and no fractions.

use core::{
    ffi::{CStr, VaList, c_char},
    fmt::{self, Write},
    slice,
};

/// Writes to `out` like `printf`. Stops at anything it doesn't know, since the
/// arguments after that can't be read.
///
/// # Safety
/// The arguments must match the format, as in C.
pub unsafe fn format(out: &mut dyn Write, format: &CStr, arguments: &mut VaList) -> fmt::Result {
    let mut rest = format.to_bytes().iter().copied();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            out.write_char(char::from(byte))?;
            continue;
        }
        let mut next = || rest.next().ok_or(fmt::Error);
        let mut kind = next()?;
        let mut limit = usize::MAX;
        if kind == b'.' {
            if next()? != b'*' {
                return Err(fmt::Error);
            }
            // SAFETY: a `*` takes an int.
            limit = usize::try_from(unsafe { arguments.next_arg::<i32>() }).unwrap_or(limit);
            kind = next()?;
        }
        let mut long = false;
        while matches!(kind, b'l' | b'z' | b'j') {
            long = true;
            kind = next()?;
        }
        // SAFETY: the caller guarantees that these are the right types.
        unsafe {
            match (kind, long) {
                (b'%', _) => out.write_char('%')?,
                (b'c', _) => out.write_char(char::from(arguments.next_arg::<i32>() as u8))?,
                (b's', _) => {
                    let text = arguments.next_arg::<*const c_char>();
                    write_text(out, text, limit)?;
                }
                (b'd' | b'i', false) => write!(out, "{}", arguments.next_arg::<i32>())?,
                (b'd' | b'i', true) => write!(out, "{}", arguments.next_arg::<i64>())?,
                (b'u', false) => write!(out, "{}", arguments.next_arg::<u32>())?,
                (b'u', true) => write!(out, "{}", arguments.next_arg::<u64>())?,
                (b'x', false) => write!(out, "{:x}", arguments.next_arg::<u32>())?,
                (b'x', true) => write!(out, "{:x}", arguments.next_arg::<u64>())?,
                (b'p', _) => write!(out, "{:#x}", arguments.next_arg::<u64>())?,
                _ => return Err(fmt::Error),
            }
        }
    }
    Ok(())
}

/// # Safety
/// `text` must be null, or have `limit` bytes or a zero before that.
unsafe fn write_text(out: &mut dyn Write, text: *const c_char, limit: usize) -> fmt::Result {
    if text.is_null() {
        return out.write_str("(null)");
    }
    let text = text.cast::<u8>();
    let mut length = 0;
    // SAFETY: the caller guarantees that this stops inside the text.
    while length < limit && unsafe { text.add(length).read() } != 0 {
        length += 1;
    }
    // SAFETY: as above.
    let bytes = unsafe { slice::from_raw_parts(text, length) };
    for chunk in bytes.utf8_chunks() {
        out.write_str(chunk.valid())?;
        if !chunk.invalid().is_empty() {
            out.write_char(char::REPLACEMENT_CHARACTER)?;
        }
    }
    Ok(())
}

/// Text in a buffer that may be too small. `length` counts everything.
pub struct Buffer<'a> {
    pub bytes: &'a mut [u8],
    pub length: usize,
}

impl Write for Buffer<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            if let Some(place) = self.bytes.get_mut(self.length) {
                *place = byte;
            }
            self.length += 1;
        }
        Ok(())
    }
}
