//! How to print through a driver. The serial port and the display both work
//! like this.

use crate::{
    Endpoint, Extra, Message, Received,
    loader::{SHARE_READ_ONLY, read_shared, write_shared},
    object::delete,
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

/// Prints any text without shared memory, one short piece at a time.
pub fn write_all(driver: Endpoint, text: &[u8]) -> Result<(), Error> {
    text.chunks(SHORT).try_for_each(|part| write(driver, part))
}

/// For drivers: copies the text of a request to the buffer, which must have room
/// for a page, and lets go of the shared memory. Returns nothing if the request
/// isn't a valid one to print.
pub fn take<'a>(own_space: u64, request: &Received, buffer: &'a mut [u8]) -> Option<&'a [u8]> {
    let length = copy(own_space, request, buffer);
    if let Some(handle) = request.capability {
        delete(handle).ok()?;
    }
    Some(&buffer[..length?])
}

fn copy(own_space: u64, request: &Received, buffer: &mut [u8]) -> Option<usize> {
    let Message { label, words } = request.message;
    match label & 0xffff_ffff {
        WRITE => {
            for (bytes, word) in buffer.as_chunks_mut::<8>().0.iter_mut().zip(words) {
                *bytes = word.to_le_bytes();
            }
            let length = (label >> 32) as usize;
            (length <= SHORT).then_some(length)
        }
        WRITE_SHARED => {
            let length = usize::try_from(words[0]).ok()?;
            let copy = buffer.get_mut(..length)?;
            read_shared(own_space, request.capability?, copy).ok()?;
            Some(length)
        }
        _ => None,
    }
}
