//! Reading numbers from text, like `strtol` and `strtod`.

/// How many bytes of white space the text starts with.
pub fn spaces(text: &[u8]) -> usize {
    text.iter().take_while(|byte| is_space(**byte)).count()
}

pub fn is_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t'..=b'\r')
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Integer {
    /// Without the sign. `u64::MAX` if it's too large.
    pub size: u64,
    pub negative: bool,
    pub too_large: bool,
    /// How many bytes it takes up, with the sign and the prefix.
    pub length: usize,
}

impl Integer {
    /// As a signed number, or the nearest one there is.
    pub fn signed(self) -> i64 {
        match (self.negative, i64::try_from(self.size)) {
            (false, Ok(size)) => size,
            (false, Err(_)) => i64::MAX,
            (true, Ok(size)) => -size,
            (true, Err(_)) => i64::MIN,
        }
    }

    /// As an unsigned number. In C, negative ones wrap around.
    pub fn unsigned(self) -> u64 {
        match self.negative && !self.too_large {
            true => self.size.wrapping_neg(),
            false => self.size,
        }
    }
}

/// Reads an integer from the start of the text. With base 0, a prefix decides. No
/// spaces may come first.
pub fn integer(text: &[u8], base: u32) -> Option<Integer> {
    let sign = matches!(text.first(), Some(b'+' | b'-')) as usize;
    let digits = &text[sign..];
    let digit = |byte: &u8, base| char::from(*byte).to_digit(base);
    let is_hexadecimal =
        matches!(digits, [b'0', b'x' | b'X', next, ..] if digit(next, 16).is_some());
    let (base, prefix) = match base {
        0 | 16 if is_hexadecimal => (16, 2),
        0 if digits.first() == Some(&b'0') => (8, 0),
        0 => (10, 0),
        2..=36 => (base, 0),
        _ => return None,
    };
    let (mut size, mut too_large, mut count) = (0_u64, false, 0);
    while let Some(digit) = digits.get(prefix + count).and_then(|b| digit(b, base)) {
        let next = size.checked_mul(base.into());
        match next.and_then(|n| n.checked_add(digit.into())) {
            Some(next) => size = next,
            None => too_large = true,
        }
        count += 1;
    }
    (count > 0).then_some(Integer {
        size: if too_large { u64::MAX } else { size },
        negative: text[0] == b'-',
        too_large,
        length: sign + prefix + count,
    })
}

/// Reads a decimal fraction from the start of the text, and says how many bytes
/// it takes up. No spaces may come first.
pub fn fraction(text: &[u8]) -> Option<(f64, usize)> {
    let digits = |from: usize| {
        let rest = text.get(from..).unwrap_or(&[]);
        rest.iter().take_while(|b| b.is_ascii_digit()).count()
    };
    let sign = |from: usize| matches!(text.get(from), Some(b'+' | b'-')) as usize;
    let start = sign(0);
    let mut end = start + digits(start);
    let mut count = end - start;
    if text.get(end) == Some(&b'.') {
        let after = digits(end + 1);
        count += after;
        if count > 0 {
            end += 1 + after;
        }
    }
    if count == 0 {
        return None;
    }
    if matches!(text.get(end), Some(b'e' | b'E')) {
        let from = end + 1 + sign(end + 1);
        match digits(from) {
            0 => {}
            power => end = from + power,
        }
    }
    let value = core::str::from_utf8(&text[..end]).ok()?.parse().ok()?;
    Some((value, end))
}
