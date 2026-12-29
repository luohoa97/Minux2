//! How to talk to the serial driver.

use crate::{
    Endpoint, Extra, Message,
    loader::{SHARE_READ_ONLY, write_shared},
};
use abi::Error;

/// The text is in the words, and its length in the label's upper half.
pub const WRITE: u64 = 1;
/// The text is in the frame that comes along, and its length in the first word.
pub const WRITE_SHARED: u64 = 2;

pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;

/// How much fits in one message.
pub const SHORT: usize = 32;

/// Writes a short text, all in registers.
pub fn write(driver: Endpoint, text: &[u8]) -> Result<(), Error> {
    if text.len() > SHORT {
        return Err(Error::TooLong);
    }
    let mut bytes = [0; SHORT];
    bytes[..text.len()].copy_from_slice(text);
    let mut words = [0; 4];
    for (word, bytes) in words.iter_mut().zip(bytes.as_chunks::<8>().0) {
        *word = u64::from_le_bytes(*bytes);
    }
    let label = WRITE | (text.len() as u64) << 32;
    check(driver.call(Message { label, words })?)
}

/// Writes up to a page of text through shared memory. `frame` is a frame of the
/// calling program, whose address space is `own_space`.
pub fn write_long(driver: Endpoint, own_space: u64, frame: u64, text: &[u8]) -> Result<(), Error> {
    write_shared(own_space, frame, text)?;
    let request = Message {
        label: WRITE_SHARED,
        words: [text.len() as u64, 0, 0, 0],
    };
    let extra = Extra {
        send: Some((frame, SHARE_READ_ONLY)),
        accept: false,
    };
    check(driver.call_with(request, extra)?.message)
}

fn check(reply: Message) -> Result<(), Error> {
    match reply.label {
        OK => Ok(()),
        _ => Err(Error::BadArgument),
    }
}
