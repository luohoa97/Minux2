//! How to talk to the keyboard driver. Keys wait in the keyboard until a program
//! asks for them, and each goes to only one.

use crate::{Endpoint, Message, clock};
use abi::Error;

/// Waits for a key for as many milliseconds as the first word says, but at most
/// [`MAX_WAIT`]. Returns it in the first word.
pub const READ: u64 = 1;

pub const OK: u64 = 0;
/// No key came in time.
pub const NOTHING: u64 = 1;
pub const REFUSED: u64 = 2;

/// The driver doesn't wait longer than this, because init would think that it
/// hangs. Ask again instead.
pub const MAX_WAIT: u64 = 500;

/// A key that was pressed. Most are the ASCII character they type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key(pub u64);

impl Key {
    pub const BACKSPACE: Self = Self(0x08);
    pub const TAB: Self = Self(0x09);
    pub const ENTER: Self = Self(0x0a);
    pub const ESCAPE: Self = Self(0x1b);
    pub const UP: Self = Self(0x100);
    pub const DOWN: Self = Self(0x101);
    pub const LEFT: Self = Self(0x102);
    pub const RIGHT: Self = Self(0x103);
    pub const HOME: Self = Self(0x104);
    pub const END: Self = Self(0x105);
    pub const DELETE: Self = Self(0x106);
    /// Not a key: someone clicked on the window's close button.
    pub const CLOSE: Self = Self(0x107);

    /// Control and C.
    pub const INTERRUPT: Self = Self::control(b'c');

    /// A letter together with the control key.
    pub const fn control(letter: u8) -> Self {
        Self((letter & 0x1f) as u64)
    }

    /// The character, if it's one that can be printed.
    pub fn character(self) -> Option<u8> {
        u8::try_from(self.0)
            .ok()
            .filter(|c| c.is_ascii_graphic() || *c == b' ')
    }
}

/// The keyboard driver.
#[derive(Clone, Copy)]
pub struct Keyboard(pub Endpoint);

impl Keyboard {
    /// Waits for the next key.
    pub fn read(self) -> Result<Key, Error> {
        loop {
            if let Some(key) = self.read_once(MAX_WAIT)? {
                return Ok(key);
            }
        }
    }

    /// Waits for the next key until the clock reaches a time.
    pub fn read_until(self, end: u64) -> Result<Option<Key>, Error> {
        loop {
            let left = end.saturating_sub(clock());
            let key = self.read_once(left)?;
            if key.is_some() || clock() >= end {
                return Ok(key);
            }
        }
    }

    fn read_once(self, limit: u64) -> Result<Option<Key>, Error> {
        let request = Message {
            label: READ,
            words: [limit, 0, 0, 0],
        };
        let reply = self.0.call(request)?;
        match reply.label {
            OK => Ok(Some(Key(reply.words[0]))),
            NOTHING => Ok(None),
            _ => Err(Error::BadArgument),
        }
    }
}
