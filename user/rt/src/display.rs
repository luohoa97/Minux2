//! How to use the display, apart from printing, which [`crate::text`] does. It
//! understands line feeds, carriage returns and backspaces.

use crate::{Endpoint, Message, text};
use abi::Error;

/// Returns the width and the height in pixels.
pub const SIZE: u64 = 16;
/// Fills a rectangle. The words are its left and top edge, its width and height,
/// each pair in one word with the second in the upper half, and a color.
pub const FILL: u64 = 17;
/// Moves the cursor to a column and a row.
pub const MOVE: u64 = 18;
/// Makes everything black, and moves the cursor to the top left.
pub const CLEAR: u64 = 19;
/// Shows the cursor, or hides it if the first word is zero.
pub const SHOW_CURSOR: u64 = 20;

/// The size of a character in pixels.
pub const CHARACTER: (u32, u32) = (8, 16);

/// Red, green and blue, each 8 bits, with blue in the lowest.
pub type Color = u32;

/// The display, or another driver that prints.
#[derive(Clone, Copy)]
pub struct Display(pub Endpoint);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rectangle {
    pub left: u32,
    pub top: u32,
    pub width: u32,
    pub height: u32,
}

impl Display {
    pub fn print(self, text: &str) -> Result<(), Error> {
        text::write_all(self.0, text.as_bytes())
    }

    /// Width and height in pixels.
    pub fn size(self) -> Result<(u32, u32), Error> {
        let [width, height, ..] = self.call(SIZE, [0; 3])?;
        Ok((width as u32, height as u32))
    }

    /// Draws a rectangle. What is outside the screen gets lost.
    pub fn fill(self, area: Rectangle, color: Color) -> Result<(), Error> {
        let corner = pair(area.left, area.top);
        let size = pair(area.width, area.height);
        self.call(FILL, [corner, size, color.into()]).map(|_| ())
    }

    pub fn move_cursor(self, column: u32, row: u32) -> Result<(), Error> {
        self.call(MOVE, [column.into(), row.into(), 0]).map(|_| ())
    }

    pub fn show_cursor(self, show: bool) -> Result<(), Error> {
        self.call(SHOW_CURSOR, [show.into(), 0, 0]).map(|_| ())
    }

    pub fn clear(self) -> Result<(), Error> {
        self.call(CLEAR, [0; 3]).map(|_| ())
    }

    fn call(self, label: u64, [a, b, c]: [u64; 3]) -> Result<[u64; 4], Error> {
        let words = [a, b, c, 0];
        let reply = self.0.call(Message { label, words })?;
        match reply.label {
            text::OK => Ok(reply.words),
            _ => Err(Error::BadArgument),
        }
    }
}

fn pair(low: u32, high: u32) -> u64 {
    u64::from(low) | u64::from(high) << 32
}
