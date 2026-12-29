//! `printf`: flags, widths and precisions with `d i u o x X c s p f F e E g G %`.
//! There is no `a` or `n`. A `long double` is the same as a double, because `build-c`
//! tells the compiler so.

use core::{
    ffi::{CStr, VaList, c_char},
    fmt::Write,
    slice,
};

/// The format has something this doesn't know.
#[derive(Debug, PartialEq, Eq)]
pub struct Unknown;

/// Where text goes, piece by piece.
pub type Output<'a> = &'a mut dyn FnMut(&[u8]);

#[derive(Clone, Copy, Default)]
struct Spec {
    left: bool,
    zeros: bool,
    /// What comes before numbers that aren't negative.
    plus: Option<u8>,
    alternate: bool,
    width: usize,
    precision: Option<usize>,
}

/// How large an integer argument is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Size {
    Byte,
    Short,
    Int,
    Long,
}

/// Writes like `printf`. Stops at anything it doesn't know, since the arguments
/// after that can't be read.
///
/// # Safety
/// The arguments must match the format, as in C.
pub unsafe fn format(out: Output, format: &CStr, arguments: &mut VaList) -> Result<(), Unknown> {
    let mut rest = format.to_bytes();
    while let Some(at) = rest.iter().position(|byte| *byte == b'%') {
        if at > 0 {
            out(&rest[..at]);
        }
        rest = &rest[at + 1..];
        // SAFETY: the caller guarantees that the arguments match.
        unsafe { directive(out, &mut rest, arguments) }?;
    }
    if !rest.is_empty() {
        out(rest);
    }
    Ok(())
}

fn take(rest: &mut &[u8]) -> Result<u8, Unknown> {
    let (first, others) = rest.split_first().ok_or(Unknown)?;
    *rest = others;
    Ok(*first)
}

fn take_number(rest: &mut &[u8]) -> usize {
    let mut number = 0_usize;
    while let Some(digit) = rest.first().filter(|b| b.is_ascii_digit()) {
        number = number
            .saturating_mul(10)
            .saturating_add((digit - b'0').into());
        *rest = &rest[1..];
    }
    number
}

/// Handles what comes after a `%`.
///
/// # Safety
/// As for [`format`].
unsafe fn directive(out: Output, rest: &mut &[u8], arguments: &mut VaList) -> Result<(), Unknown> {
    let mut spec = Spec::default();
    loop {
        match rest.first() {
            Some(b'-') => spec.left = true,
            Some(b'0') => spec.zeros = true,
            Some(b'+') => spec.plus = Some(b'+'),
            Some(b' ') => spec.plus = spec.plus.or(Some(b' ')),
            Some(b'#') => spec.alternate = true,
            _ => break,
        }
        *rest = &rest[1..];
    }
    if rest.first() == Some(&b'*') {
        *rest = &rest[1..];
        // SAFETY: a `*` takes an int.
        let width = unsafe { arguments.next_arg::<i32>() };
        spec.left |= width < 0;
        spec.width = width.unsigned_abs() as usize;
    } else {
        spec.width = take_number(rest);
    }
    if rest.first() == Some(&b'.') {
        *rest = &rest[1..];
        spec.precision = if rest.first() == Some(&b'*') {
            *rest = &rest[1..];
            // SAFETY: as above. A negative one counts as none.
            usize::try_from(unsafe { arguments.next_arg::<i32>() }).ok()
        } else {
            Some(take_number(rest))
        };
    }
    let mut kind = take(rest)?;
    let mut size = Size::Int;
    loop {
        size = match kind {
            b'h' if size == Size::Short => Size::Byte,
            b'h' => Size::Short,
            b'l' | b'z' | b'j' | b't' => Size::Long,
            // Only for fractions, where it makes no difference.
            b'L' => size,
            _ => break,
        };
        kind = take(rest)?;
    }
    // SAFETY: the caller guarantees that these are the right types. Smaller ones
    // arrive as int.
    unsafe {
        match kind {
            b'%' => out(b"%"),
            b'c' => spec.pad(out, b"", &[arguments.next_arg::<i32>() as u8], false),
            b's' => {
                let text = arguments.next_arg::<*const c_char>();
                spec.pad(out, b"", text_of(text, spec.precision), false);
            }
            b'd' | b'i' => {
                let value: i64 = match size {
                    Size::Long => arguments.next_arg::<i64>(),
                    Size::Int => arguments.next_arg::<i32>().into(),
                    Size::Short => (arguments.next_arg::<i32>() as i16).into(),
                    Size::Byte => (arguments.next_arg::<i32>() as i8).into(),
                };
                let sign = if value < 0 { Some(b'-') } else { spec.plus };
                spec.integer(out, sign.as_slice(), value.unsigned_abs(), 10, false);
            }
            b'u' | b'o' | b'x' | b'X' => {
                let value: u64 = match size {
                    Size::Long => arguments.next_arg::<u64>(),
                    Size::Int => arguments.next_arg::<u32>().into(),
                    Size::Short => (arguments.next_arg::<u32>() as u16).into(),
                    Size::Byte => (arguments.next_arg::<u32>() as u8).into(),
                };
                let (base, prefix): (_, &[u8]) = match kind {
                    b'u' => (10, b""),
                    b'o' => (8, b"0"),
                    b'x' => (16, b"0x"),
                    _ => (16, b"0X"),
                };
                let prefix = if spec.alternate && value != 0 {
                    prefix
                } else {
                    b""
                };
                spec.integer(out, prefix, value, base, kind == b'X');
            }
            b'p' => spec.integer(out, b"0x", arguments.next_arg::<u64>(), 16, false),
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' => {
                spec.fraction(out, arguments.next_arg::<f64>(), kind);
            }
            _ => return Err(Unknown),
        }
    }
    Ok(())
}

impl Spec {
    /// Writes `prefix` and `text`, with spaces or zeros up to the width.
    fn pad(&self, out: Output, prefix: &[u8], text: &[u8], zeros: bool) {
        let missing = self.width.saturating_sub(prefix.len() + text.len());
        let zeros = zeros && !self.left;
        if !zeros && !self.left {
            repeat(out, b' ', missing);
        }
        out(prefix);
        if zeros {
            repeat(out, b'0', missing);
        }
        out(text);
        if self.left {
            repeat(out, b' ', missing);
        }
    }

    fn integer(&self, out: Output, prefix: &[u8], mut value: u64, base: u64, upper: bool) {
        let mut digits = [b'0'; 128];
        let mut start = digits.len();
        while value > 0 {
            start -= 1;
            let digit = (value % base) as u8;
            digits[start] = match digit {
                0..=9 => b'0' + digit,
                _ if upper => b'A' + digit - 10,
                _ => b'a' + digit - 10,
            };
            value /= base;
        }
        // The rest is zeros already, which are enough for anything sensible.
        let least = self.precision.unwrap_or(1).min(digits.len());
        let start = start.min(digits.len() - least);
        self.pad(
            out,
            prefix,
            &digits[start..],
            self.zeros && self.precision.is_none(),
        );
    }

    fn fraction(&self, out: Output, value: f64, kind: u8) {
        let size = value.abs();
        let mut text = Text([0; ROOM], 0);
        let digits = self.precision.unwrap_or(6).min(100);
        // All of these fit.
        let _ = match kind.to_ascii_lowercase() {
            _ if size.is_nan() => write!(text, "nan"),
            _ if size.is_infinite() => write!(text, "inf"),
            b'f' => self.plain(&mut text, size, digits),
            b'e' => self.scientific(&mut text, size, digits),
            _ => self.shorter(&mut text, size, digits.max(1)),
        };
        if kind.is_ascii_uppercase() {
            text.0[..text.1].make_ascii_uppercase();
        }
        let sign = if value.is_sign_negative() {
            Some(b'-')
        } else {
            self.plus
        };
        let zeros = self.zeros && value.is_finite();
        self.pad(out, sign.as_slice(), &text.0[..text.1], zeros);
    }

    /// `%f`
    fn plain(&self, text: &mut Text, size: f64, digits: usize) -> core::fmt::Result {
        write!(text, "{size:.digits$}")?;
        if self.alternate && digits == 0 {
            text.write_str(".")?;
        }
        Ok(())
    }

    /// `%e`
    fn scientific(&self, text: &mut Text, size: f64, digits: usize) -> core::fmt::Result {
        let power = write_power_of_ten(text, size, digits)?;
        if self.alternate && digits == 0 {
            text.write_str(".")?;
        }
        let sign = if power < 0 { '-' } else { '+' };
        write!(text, "e{sign}{:02}", power.abs())
    }

    /// `%g`: whichever of the other two is better for this size, without zeros at
    /// the end.
    fn shorter(&self, text: &mut Text, size: f64, digits: usize) -> core::fmt::Result {
        // Rounding can lead to one digit more, so this has to round first.
        let power = write_power_of_ten(text, size, digits - 1)?;
        let is_scientific = power < -4 || power >= digits as i32;
        if !is_scientific {
            text.1 = 0;
            let digits = (digits as i32 - 1 - power) as usize;
            write!(text, "{size:.digits$}")?;
        }
        let has_point = text.0[..text.1].contains(&b'.');
        if self.alternate {
            if !has_point {
                text.write_str(".")?;
            }
        } else if has_point {
            while text.0[text.1 - 1] == b'0' {
                text.1 -= 1;
            }
            if text.0[text.1 - 1] == b'.' {
                text.1 -= 1;
            }
        }
        if is_scientific {
            let sign = if power < 0 { '-' } else { '+' };
            write!(text, "e{sign}{:02}", power.abs())?;
        }
        Ok(())
    }
}

/// The longest number has 309 digits before the point.
const ROOM: usize = 512;

struct Text([u8; ROOM], usize);

impl Write for Text {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let place = self.0.get_mut(self.1..self.1 + text.len());
        place
            .ok_or(core::fmt::Error)?
            .copy_from_slice(text.as_bytes());
        self.1 += text.len();
        Ok(())
    }
}

/// Writes a number between 1 and 10 to the empty text. Returns the power of ten
/// that it must be multiplied with.
fn write_power_of_ten(text: &mut Text, size: f64, digits: usize) -> Result<i32, core::fmt::Error> {
    // Rust writes 1500 as `1.5e3`.
    write!(text, "{size:.digits$e}")?;
    let all = &text.0[..text.1];
    let at = all.iter().position(|b| *b == b'e');
    let at = at.ok_or(core::fmt::Error)?;
    let power = str::from_utf8(&all[at + 1..]).ok();
    let power = power.and_then(|power| power.parse().ok());
    text.1 = at;
    power.ok_or(core::fmt::Error)
}

fn repeat(out: Output, byte: u8, mut count: usize) {
    let some = [byte; 32];
    while count > 0 {
        let now = count.min(some.len());
        out(&some[..now]);
        count -= now;
    }
}

/// # Safety
/// `text` must be null, or have `limit` bytes or a zero before that. It must stay
/// for as long as the result is used.
unsafe fn text_of<'a>(text: *const c_char, limit: Option<usize>) -> &'a [u8] {
    if text.is_null() {
        return b"(null)";
    }
    let text = text.cast::<u8>();
    let mut length = 0;
    // SAFETY: the caller guarantees that this stops inside the text.
    while limit.is_none_or(|limit| length < limit) && unsafe { text.add(length).read() } != 0 {
        length += 1;
    }
    // SAFETY: as above.
    unsafe { slice::from_raw_parts(text, length) }
}
