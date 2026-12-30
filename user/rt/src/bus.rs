//! How programs reach the bus, where they speak D-Bus with each other.
//!
//! Nobody can just join. Whoever starts a program [introduces](introduce) it, with the names
//! that it may own and talk to, and only those that the one who does it may use itself. The
//! bus acts as if there were no others.
//!
//! What goes through a [`Connection`] are the bytes of the protocol. No call waits for other
//! programs.

use crate::{
    Endpoint, Extra, Message, Notification,
    object::{self, Source, delete, make},
    picker::{SHORT, bytes, words},
};
use abi::{Error, kind, rights};
use core::num::NonZeroU32;

/// The badge of init, which may use every name. Otherwise, only [`introduce`]d ones can call.
pub const ROOT: u64 = 1 << 62;

/// Makes a connection that may use the same names. Takes a notification for news, which also
/// says when the program is gone. The new one can only use [`LIMIT`] and [`READY`] at first.
pub const JOIN: u64 = 1;
/// Adds to the text with the names that it may use. The text is in the words, and its length
/// in the label's upper half.
pub const LIMIT: u64 = 2;
/// The first word says whether there is such a text, which can be empty. Fails if it has names
/// that the first connection may not use. If there is one, the connection is for another
/// program. Then the second word is the number by which the [picker](crate::picker) knows that,
/// or 0. The bus tells others, but only believes one that may use every name.
pub const READY: u64 = 3;
/// Sends bytes, as [`LIMIT`] does.
pub const WRITE: u64 = 4;
/// Returns bytes in the same way. If there are none, a notification says when that changes.
pub const READ: u64 = 5;
pub const LEAVE: u64 = 6;

/// Reply labels. For [`READ`], the length is in the upper half.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;

/// How long the names of a program can be.
pub const MAX_LIMIT: usize = 4096;

/// How long [`introduce`] waits for each answer, in milliseconds.
const ANSWER_WITHIN: NonZeroU32 = NonZeroU32::new(1000).unwrap();

/// Why there is no connection. The bus doesn't say more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

impl From<Error> for Refused {
    fn from(_: Error) -> Self {
        Self
    }
}

fn call(to: Endpoint, label: u64, words: [u64; 4]) -> Result<Message, Refused> {
    let answer = to.call_for(Message { label, words }, ANSWER_WITHIN)?;
    match answer.label & 0xffff_ffff {
        OK => Ok(answer),
        _ => Err(Refused),
    }
}

fn join(
    from: Endpoint,
    notification: u64,
    limit: Option<&str>,
    picker: Option<u64>,
) -> Result<u64, Refused> {
    let request = Message {
        label: JOIN,
        ..Message::default()
    };
    let extra = Extra {
        send: Some((notification, rights::SEND)),
        accept: true,
    };
    let answer = from.call_with_for(request, extra, ANSWER_WITHIN)?;
    let new = answer.capability.ok_or(Refused)?;
    let to = Endpoint(new);
    let mut parts = limit.unwrap_or("").as_bytes().chunks(SHORT);
    let result = parts
        .try_for_each(|part| call(to, LIMIT | (part.len() as u64) << 32, words(part)).map(|_| ()))
        .and_then(|()| {
            call(
                to,
                READY,
                [limit.is_some().into(), picker.unwrap_or(0), 0, 0],
            )
        });
    match result {
        Ok(_) => Ok(new),
        Err(why) => {
            let _ = delete(new);
            Err(why)
        }
    }
}

/// Makes a connection for a program that starts. `limit` is what it may do, one line for
/// each name: `own org.example.Name` or `talk org.example.*`. A comma ends a line too. Without
/// it, that's the same as for this one. `picker` is the number that the picker has for the
/// program, if it knows it, see [`READY`]. `region` is memory that goes away with the program.
/// Returns a handle.
pub fn introduce(
    from: Endpoint,
    limit: Option<&str>,
    picker: Option<u64>,
    region: impl Source,
) -> Result<u64, Refused> {
    let notification = make(region, kind::NOTIFICATION)?;
    let result = join(from, notification, limit, picker);
    delete(notification)?;
    result
}

/// A program's own stream of messages.
pub struct Connection(Endpoint);

impl Connection {
    /// `given` is what [`introduce`] made. The bus sets the `bits` of `news`.
    pub fn new(given: Endpoint, news: Notification, bits: u64) -> Result<Self, Refused> {
        let news = object::copy(news.0, rights::SEND | rights::GRANT, bits)?;
        let result = join(given, news, None, None);
        delete(news)?;
        Ok(Self(Endpoint(result?)))
    }

    /// Fails if the bus ended the connection.
    pub fn write(&self, data: &[u8]) -> Result<(), Refused> {
        for part in data.chunks(SHORT) {
            call(self.0, WRITE | (part.len() as u64) << 32, words(part))?;
        }
        Ok(())
    }

    /// Returns some bytes, and how many there are. If it's 0, there will be news.
    pub fn read(&self) -> Result<([u8; SHORT], usize), Refused> {
        let answer = call(self.0, READ, [0; 4])?;
        let length = (answer.label >> 32) as usize;
        Ok((bytes(answer.words), length.min(SHORT)))
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = call(self.0, LEAVE, [0; 4]);
        let _ = delete(self.0.0);
    }
}
