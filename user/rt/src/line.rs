//! Short texts with numbers in them, without an allocator.

use core::fmt;

/// Up to 120 bytes of text. What doesn't fit gets lost.
pub struct Line {
    bytes: [u8; 120],
    length: usize,
}

impl Line {
    /// See [`crate::line!`].
    pub fn new(text: fmt::Arguments) -> Self {
        let mut line = Self {
            bytes: [0; 120],
            length: 0,
        };
        // It only fails if there is no more room.
        let _ = fmt::Write::write_fmt(&mut line, text);
        line
    }

    pub fn as_str(&self) -> &str {
        str::from_utf8(&self.bytes[..self.length]).expect("only whole characters go in")
    }
}

impl fmt::Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = self.bytes.len() - self.length;
        let fits = &text[..text.floor_char_boundary(room)];
        self.bytes[self.length..][..fits.len()].copy_from_slice(fits.as_bytes());
        self.length += fits.len();
        if fits == text {
            Ok(())
        } else {
            Err(fmt::Error)
        }
    }
}

impl fmt::Display for Line {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Like `format!`, but makes a [`Line`].
#[macro_export]
macro_rules! line {
    ($($arg:tt)*) => {
        $crate::line::Line::new(format_args!($($arg)*))
    };
}
