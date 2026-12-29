//! How a shell asks the user what a downloaded program may do. The service for that shows
//! the question in front of everything else, and remembers the answer.
//!
//! The answer is only a yes or a no. Nothing goes from the service to the program: whoever
//! starts it has what it asks for, and hands it over or doesn't. So the service itself can
//! neither read files nor reach the internet.
//!
//! Only those that init lets call the service can use [`CONNECT`]. A program that a shell
//! started can't, so it can't ask for itself, and it can't answer either.
//!
//! The user may take minutes, so [`Question::ask`] only sends the question, and
//! [`Question::answer`] says how it went.

use crate::{
    Endpoint, Extra, Message,
    object::{Source, delete, make},
    picker::{SHORT, bytes, words},
    sleep,
};
use abi::{Error, kind, rights};
use core::num::NonZeroU32;

/// The service's name in init's list.
pub const SERVICE: &str = "permissions";

/// Marks the badges of connections. Those that init hands out are small numbers.
pub const CONNECTION: u64 = 1 << 63;

/// Only without [`CONNECTION`]. Takes a notification that goes away with whoever asks, and
/// returns a connection. The first word says what that is for.
pub const CONNECT: u64 = 1;
/// The others are for connections. This adds to the text. The bytes are in the words, see
/// [`label_for`].
pub const TEXT: u64 = 2;
/// Asks the user what the text says, see [`Question::ask`].
pub const ASK: u64 = 3;
/// Returns [`WAITING`] until there is an answer.
pub const ANSWER: u64 = 4;
/// Returns a part of the list of answers from the byte in the first word on, with a label
/// like for [`TEXT`]. With 0, the list gets made again.
pub const LIST: u64 = 5;
/// Forgets the answers for programs with the name in the text. Returns how many.
pub const FORGET: u64 = 6;

/// What a connection is for.
pub const TO_ASK: u64 = 0;
pub const TO_MANAGE: u64 = 1;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
pub const WAITING: u64 = 2;
pub const ALLOWED: u64 = 3;
/// With 1 in the first word if the user said so earlier.
pub const DENIED: u64 = 4;
/// The user closed the question, or nothing can show it.
pub const NO_ANSWER: u64 = 5;

/// How long the text of a question can be.
pub const MAX_TEXT: usize = 2048;

/// A label for so many bytes that belong to this place of a text. Whoever sends the same
/// again, because the answer took too long, changes nothing.
pub fn label_for(label: u64, length: usize, place: usize) -> u64 {
    label | (length as u64) << 32 | (place as u64) << 40
}

/// The label, how many bytes there are, and their place.
pub fn split_label(label: u64) -> (u64, usize, usize) {
    let length = (label >> 32) as usize & 0xff;
    (label & 0xffff_ffff, length, (label >> 40) as usize)
}

/// How long each call waits before it looks whether to go on, in milliseconds.
const PATIENCE: NonZeroU32 = NonZeroU32::new(1000).unwrap();
/// How often [`connect`] tries. The service can still be loading.
const TRIES: usize = 30;
/// How often to look for the answer, in milliseconds.
const LOOK_EVERY: u64 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Allowed,
    Denied { is_old: bool },
    None,
}

/// Makes a connection. `region` pays for what tells the service that the program with the
/// connection is gone, so it must go away with that. Delete the result once it's used.
pub fn connect(service: Endpoint, purpose: u64, region: impl Source) -> Result<u64, Error> {
    let notification = make(region, kind::NOTIFICATION)?;
    let request = Message {
        label: CONNECT,
        words: [purpose, 0, 0, 0],
    };
    let mut result = Err(Error::TimedOut);
    for _ in 0..TRIES {
        let extra = Extra {
            send: Some((notification, rights::SEND)),
            accept: true,
        };
        result = service.call_with_for(request, extra, PATIENCE);
        if !matches!(result, Err(Error::TimedOut)) {
            break;
        }
    }
    delete(notification)?;
    let reply = result?;
    match reply.message.label {
        OK => reply.capability.ok_or(Error::Disconnected),
        _ => Err(Error::Disconnected),
    }
}

/// Also goes on if the service is busy, for example with drawing.
fn call(service: Endpoint, label: u64, words: [u64; 4]) -> Result<Message, Error> {
    loop {
        match service.call_for(Message { label, words }, PATIENCE) {
            // Init restarts it if it never answers, and then this fails.
            Err(Error::TimedOut) => {}
            result => return result,
        }
    }
}

fn send_text(service: Endpoint, text: &str) -> Result<(), Error> {
    for (i, part) in text.as_bytes().chunks(SHORT).enumerate() {
        let label = label_for(TEXT, part.len(), i * SHORT);
        if call(service, label, words(part))?.label != OK {
            return Err(Error::TooLong);
        }
    }
    Ok(())
}

/// A connection [to ask](TO_ASK), for one question.
pub struct Question(pub Endpoint);

impl Question {
    /// The text has a line `id` with a hash of the program and of what it wants, a line
    /// `name`, a line `path`, and then one for each [`Want`](crate::start::Want).
    pub fn ask(&self, text: &str) -> Result<(), Error> {
        send_text(self.0, text)?;
        match call(self.0, ASK, [0; 4])?.label {
            OK => Ok(()),
            _ => Err(Error::BadArgument),
        }
    }

    /// Waits for as long as the user needs.
    pub fn answer(&self) -> Result<Answer, Error> {
        loop {
            let reply = call(self.0, ANSWER, [0; 4])?;
            return Ok(match reply.label {
                WAITING => {
                    sleep(LOOK_EVERY);
                    continue;
                }
                ALLOWED => Answer::Allowed,
                DENIED => Answer::Denied {
                    is_old: reply.words[0] == 1,
                },
                _ => Answer::None,
            });
        }
    }
}

/// A connection [to manage](TO_MANAGE) the answers.
pub struct Manager(pub Endpoint);

impl Manager {
    /// Calls `f` with parts of a text. It has a line for each answer: the program, whether
    /// it may, its path when it asked, and what it asked for, with tabs in between.
    pub fn list(&self, mut f: impl FnMut(&[u8])) -> Result<(), Error> {
        let mut done = 0;
        loop {
            let reply = call(self.0, LIST, [done, 0, 0, 0])?;
            let (label, length, _) = split_label(reply.label);
            if label != OK || length > SHORT {
                return Err(Error::Disconnected);
            }
            if length == 0 {
                return Ok(());
            }
            f(&bytes(reply.words)[..length]);
            done += length as u64;
        }
    }

    /// The programs with this name ask again when they start next. Returns how many answers
    /// that were.
    pub fn forget(&self, name: &str) -> Result<u64, Error> {
        send_text(self.0, name)?;
        let reply = call(self.0, FORGET, [0; 4])?;
        match reply.label {
            OK => Ok(reply.words[0]),
            _ => Err(Error::Disconnected),
        }
    }
}
