//! How to talk to the keyboard driver. Keys wait in the keyboard until a program
//! asks for them, and each goes to only one.

use crate::{Endpoint, Extra, Message, clock};
use abi::{Error, rights};

/// Waits for a key for as many milliseconds as the first word says, but at most
/// [`MAX_WAIT`]. Returns it in the first word.
pub const READ: u64 = 1;

/// Sends a notification that tells this program about new keys, instead of the one
/// from before. Comes at once if a key waits already.
pub const LISTEN: u64 = 2;

pub const OK: u64 = 0;
/// No key came in time.
pub const NOTHING: u64 = 1;
pub const REFUSED: u64 = 2;

/// The driver doesn't wait longer than this, because init would think that it
/// hangs. Ask again instead.
pub const MAX_WAIT: u64 = 500;

pub use vt::{Decoder, Key};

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

    /// Notifies this when there are keys. It needs the send and the grant right.
    pub fn listen(self, notification: u64) -> Result<(), Error> {
        let message = Message {
            label: LISTEN,
            ..Message::default()
        };
        let extra = Extra {
            send: Some((notification, rights::SEND)),
            accept: false,
        };
        match self.0.call_with(message, extra)?.message.label {
            OK => Ok(()),
            _ => Err(Error::BadArgument),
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

    /// Waits up to a number of milliseconds for a key.
    pub fn read_once(self, limit: u64) -> Result<Option<Key>, Error> {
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
