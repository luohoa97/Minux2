//! How the file service of an encrypted home gets the key for it.
//!
//! The service that checks passwords has the key for a moment after a login. It gives it to one
//! caller, in parts, because a message is small, and wipes its own copy with the last part.

use crate::{Endpoint, Message};
use abi::Error;

/// The call. The word says which part, from 0 on.
pub const HOME_KEY: u64 = 0x6b65_7900;
/// The first part is the user's name with zeros behind it, and each of the others is half
/// of the key.
pub const PARTS: usize = 3;
pub const PART: usize = 32;
pub const KEY: usize = 64;

/// The label of a reply with a part. Any other says that there is none for this caller.
pub const HERE: u64 = 1;

/// Asks for all of it. It's gone after that, so nobody can ask again until the next login. The
/// key goes to `key`, and the name comes back as its bytes and its length.
pub fn ask(accounts: Endpoint, key: &mut [u8; KEY]) -> Result<([u8; PART], usize), Error> {
    let part = |i: usize, to: &mut [u8]| {
        let request = Message {
            label: HOME_KEY,
            words: [i as u64, 0, 0, 0],
        };
        let reply = accounts.call(request)?;
        if reply.label != HERE {
            return Err(Error::MissingRight);
        }
        for (bytes, word) in to.chunks_mut(8).zip(reply.words) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        Ok(())
    };
    let mut name = [0; PART];
    part(0, &mut name)?;
    for (i, half) in key.chunks_mut(PART).enumerate() {
        part(1 + i, half)?;
    }
    let length = name.iter().position(|byte| *byte == 0).unwrap_or(PART);
    Ok((name, length))
}
