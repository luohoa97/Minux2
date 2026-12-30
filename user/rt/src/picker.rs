//! How a program asks the user for a file. It never sees directories, lists or paths: the
//! picker shows a window, the user picks, and the program gets a capability for that one
//! file, and maybe its [name](NAME).
//!
//! Whoever starts a program [introduces](introduce) it to the picker, with the name that
//! the system knows it by. So the window can say who asks, and a program can't lie about
//! that. It gets a connection, which works for as long as the program runs.
//!
//! The user may take minutes, so [`Picker::save`] and the like only open the window, and
//! [`Picker::answer`] says how it went.

use crate::{
    Endpoint, Extra, Message,
    object::{Source, delete, make},
};
use abi::{Error, kind, rights};
use core::num::NonZeroU32;

/// The badge of the capability that may use [`INTRODUCE`]. Init's own badges are small
/// numbers.
pub const MAY_INTRODUCE: u64 = 1 << 62;

/// The badge of the capability that may use [`ASK_FOR`]. Only the portal has it, which programs
/// ask over D-Bus instead of here.
pub const MAY_ASK_FOR: u64 = 1 << 61;

/// Only with [`MAY_INTRODUCE`]. The words are the program's name, with zeros at the end.
/// Takes a notification that goes away with the program, and returns a connection, and in the
/// first word the program's number. No other program ever has the same. With
/// [`ONLY_READS`] in the label's upper half, the program can't change what it opens.
pub const INTRODUCE: u64 = 1;
/// The others are for connections. This adds to the name that the picker suggests. The
/// text is in the words, and its length in the label's upper half.
pub const SUGGEST: u64 = 2;
/// Opens a window that asks where to save something. The first word has [`AND_READ`],
/// [`KEEP`] and [`IS_PATH`], or none of them.
pub const SAVE: u64 = 3;
/// Returns [`WAITING`] while the window is open, and a grant of the file once the user
/// picked one. A file to save in is empty, and the grant is only to write there, unless the
/// program asked for something else. The first word is a number for the file. A program gets the same
/// one when the user picks the same file again.
pub const ANSWER: u64 = 4;
/// Closes the window, and forgets what was suggested.
pub const FORGET: u64 = 5;
/// Opens a window that asks which file to open. The grant is to read it, and to change it
/// too, unless the program is one that [only reads](ONLY_READS) or nobody can. The first word
/// has [`IS_PATH`] or [`DIRECTORY`], or none of them.
pub const OPEN: u64 = 6;
/// Returns a part of a picked file's name, from the byte in the first word on. After the end
/// there are zeros. The second word is the number of the file, or 0 for the last one.
pub const NAME: u64 = 7;
/// Returns a grant of the file with the number in the first word, if the user picked it for
/// this program through [`ASK_FOR`] and it wasn't taken since.
pub const TAKE: u64 = 8;
/// Only with [`MAY_ASK_FOR`]. Returns a connection that asks for the program with this number.
/// It works like the program's own, except that [`ANSWER`] returns no grant: the picker keeps
/// that until the program [takes](TAKE) it.
pub const ASK_FOR: u64 = 9;

// For what people drag from one window to another. The program that they drag from gives the
// picker its own grants of the files after they let go, and gets a key. That goes to the other
// program with the rest of what is dragged, and there it's good for the files, once.

/// Adds to the path of the next file to [give](GIVE). Like [`SUGGEST`].
pub const GIVE_PATH: u64 = 10;
/// Takes a grant of the file or directory whose path was said, if it's really that one and in
/// the user's own directory. The path can also be one that this program got for a picked file.
pub const GIVE: u64 = 11;
/// Returns the key for everything that this program gave since the last one.
pub const FINISH: u64 = 12;
/// The words are the key. Returns how many files there are.
pub const RECEIVE: u64 = 13;
/// Returns a part of the next received file's path, from the byte in the first word on. After
/// the end there are zeros.
pub const NEXT_PATH: u64 = 14;
/// Returns the grant of the next received file, with at most the rights of the program that gave
/// it.
pub const NEXT: u64 = 15;

/// How many files go into one drag. A program can't have many more open.
pub const MAX_GIVEN: usize = 64;

pub const ONLY_READS: u64 = 1;
/// The program can also read the file, for as long as it runs.
pub const AND_READ: u64 = 1;
/// If the user picks a file that's there, what is in it stays.
pub const KEEP: u64 = 2;
/// What was suggested is a path from the user's own directory, because the user typed one.
/// The window starts in that directory, if it's there. The program doesn't hear whether it is.
pub const IS_PATH: u64 = 4;
/// The user picks a directory instead of a file. The program can read what is in it, and make,
/// change and remove files there, unless it's one that [only reads](ONLY_READS).
pub const DIRECTORY: u64 = 8;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
/// There is a window already, maybe for another program.
pub const BUSY: u64 = 2;
pub const WAITING: u64 = 3;
/// The user doesn't want to.
pub const CANCELLED: u64 = 4;

/// How long [`introduce`] waits, in milliseconds. A program starts without a connection
/// rather than hold up the one that starts it.
const ANSWER_WITHIN: NonZeroU32 = NonZeroU32::new(1000).unwrap();

/// How much text fits in one message.
pub const SHORT: usize = 32;
/// How long a suggested name can be. The picker makes it shorter, too.
pub const MAX_SUGGESTION: usize = 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Busy,
    Waiting,
    Cancelled,
    /// The picker is gone, or doesn't know this program.
    Refused,
}

impl From<Error> for Failure {
    fn from(_: Error) -> Self {
        Self::Refused
    }
}

fn check(reply: Message) -> Result<(), Failure> {
    match reply.label {
        OK => Ok(()),
        BUSY => Err(Failure::Busy),
        WAITING => Err(Failure::Waiting),
        CANCELLED => Err(Failure::Cancelled),
        _ => Err(Failure::Refused),
    }
}

/// The opposite of [`bytes`], with zeros at the end, for at most [`SHORT`] bytes.
pub fn words(text: &[u8]) -> [u64; 4] {
    let mut bytes = [0; SHORT];
    bytes[..text.len()].copy_from_slice(text);
    let words = bytes.as_chunks().0;
    core::array::from_fn(|i| u64::from_le_bytes(words[i]))
}

/// The bytes in the words of a message.
pub fn bytes(words: [u64; 4]) -> [u8; SHORT] {
    let mut bytes = [0; SHORT];
    for (part, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
        *part = word.to_le_bytes();
    }
    bytes
}

/// Makes a connection for a program that is about to start. `region` pays for what tells
/// the picker that the program is gone, so it must go away with the program. Only the
/// first [`SHORT`] bytes of the name count. Delete the connection once the program has it. The
/// second value is the program's number.
pub fn introduce(
    picker: Endpoint,
    name: &str,
    only_reads: bool,
    region: impl Source,
) -> Result<(u64, u64), Failure> {
    let name = &name.as_bytes()[..name.floor_char_boundary(SHORT)];
    let notification = make(region, kind::NOTIFICATION)?;
    let request = Message {
        label: INTRODUCE | if only_reads { ONLY_READS << 32 } else { 0 },
        words: words(name),
    };
    let extra = Extra {
        send: Some((notification, rights::SEND)),
        accept: true,
    };
    let reply = picker.call_with_for(request, extra, ANSWER_WITHIN);
    delete(notification)?;
    let reply = reply?;
    check(reply.message)?;
    let connection = reply.capability.ok_or(Failure::Refused)?;
    Ok((connection, reply.message.words[0]))
}

/// Returns a connection that asks for the program with this number. Delete it in the end.
/// `picker` is the capability with [`MAY_ASK_FOR`].
pub fn ask_for(picker: Endpoint, number: u64) -> Result<Picker, Failure> {
    let request = Message {
        label: ASK_FOR,
        words: [number, 0, 0, 0],
    };
    let extra = Extra {
        send: None,
        accept: true,
    };
    let reply = picker.call_with(request, extra)?;
    check(reply.message)?;
    let connection = reply.capability.ok_or(Failure::Refused)?;
    Ok(Picker(Endpoint(connection)))
}

/// A program's connection to the picker.
#[derive(Clone, Copy)]
pub struct Picker(pub Endpoint);

impl Picker {
    fn call(self, label: u64, words: [u64; 4]) -> Result<(), Failure> {
        check(self.0.call(Message { label, words })?)
    }

    /// Asks where to save something. The name is only a suggestion, and can be any bytes.
    /// `how` is for [`SAVE`].
    pub fn save(self, name: &[u8], how: u64) -> Result<(), Failure> {
        self.suggest(name)?;
        self.call(SAVE, [how, 0, 0, 0])
    }

    fn suggest(self, name: &[u8]) -> Result<(), Failure> {
        self.forget()?;
        self.say(SUGGEST, &name[..name.len().min(MAX_SUGGESTION)])
    }

    fn say(self, label: u64, text: &[u8]) -> Result<(), Failure> {
        for part in text.chunks(SHORT) {
            self.call(label | (part.len() as u64) << 32, words(part))?;
        }
        Ok(())
    }

    /// Gives a file for another program, see [`GIVE`]. The grant needs the right to be handed on,
    /// and stays with the caller.
    pub fn give(self, path: &[u8], grant: Endpoint) -> Result<(), Failure> {
        self.say(GIVE_PATH, path)?;
        let request = Message {
            label: GIVE,
            words: [0; 4],
        };
        let extra = Extra {
            send: Some((grant.0, rights::SEND)),
            accept: false,
        };
        check(self.0.call_with(request, extra)?.message)
    }

    /// Returns the key for what this program gave.
    pub fn finish(self) -> Result<[u64; 4], Failure> {
        let reply = self.0.call(Message {
            label: FINISH,
            words: [0; 4],
        })?;
        check(reply)?;
        Ok(reply.words)
    }

    /// Trades a key for the files. Returns how many there are to [take](Self::next).
    pub fn receive(self, key: [u64; 4]) -> Result<u64, Failure> {
        let reply = self.0.call(Message {
            label: RECEIVE,
            words: key,
        })?;
        check(reply)?;
        Ok(reply.words[0])
    }

    /// Writes the next received file's path to the start of `to`, and returns its length and the
    /// grant.
    pub fn next(self, to: &mut [u8]) -> Result<(usize, Endpoint), Failure> {
        let length = self.text(NEXT_PATH, 0, to)?;
        let (grant, _) = self.call_for_grant(NEXT, 0)?;
        Ok((length, grant.ok_or(Failure::Refused)?))
    }

    /// Asks which file to open.
    pub fn open(self) -> Result<(), Failure> {
        self.forget()?;
        self.call(OPEN, [0; 4])
    }

    /// Asks for a directory.
    pub fn open_directory(self) -> Result<(), Failure> {
        self.forget()?;
        self.call(OPEN, [DIRECTORY, 0, 0, 0])
    }

    /// Like [`Self::open`], starting with this one. The path goes from the user's own directory.
    pub fn open_path(self, path: &[u8]) -> Result<(), Failure> {
        self.suggest(path)?;
        self.call(OPEN, [IS_PATH, 0, 0, 0])
    }

    /// Returns a [grant](crate::files) of the file and its number, or [`Failure::Waiting`].
    pub fn answer(self) -> Result<(Endpoint, u64), Failure> {
        let (grant, number) = self.call_for_grant(ANSWER, 0)?;
        Ok((grant.ok_or(Failure::Refused)?, number))
    }

    /// The same for a connection from [`ask_for`]. Returns only the number.
    pub fn answer_for(self) -> Result<u64, Failure> {
        let (_, number) = self.call_for_grant(ANSWER, 0)?;
        Ok(number)
    }

    /// Returns a grant of the file with this number, if there is one to [take](TAKE).
    pub fn take(self, number: u64) -> Result<Endpoint, Failure> {
        let (grant, _) = self.call_for_grant(TAKE, number)?;
        grant.ok_or(Failure::Refused)
    }

    fn call_for_grant(self, label: u64, word: u64) -> Result<(Option<Endpoint>, u64), Failure> {
        let request = Message {
            label,
            words: [word, 0, 0, 0],
        };
        let extra = Extra {
            send: None,
            accept: true,
        };
        let reply = self.0.call_with(request, extra)?;
        check(reply.message)?;
        Ok((reply.capability.map(Endpoint), reply.message.words[0]))
    }

    /// Writes the last picked file's name to the start of `to`, and returns its length.
    pub fn name(self, to: &mut [u8]) -> Result<usize, Failure> {
        self.name_of(0, to)
    }

    /// The same for the file with this number.
    pub fn name_of(self, number: u64, to: &mut [u8]) -> Result<usize, Failure> {
        self.text(NAME, number, to)
    }

    fn text(self, label: u64, number: u64, to: &mut [u8]) -> Result<usize, Failure> {
        let mut length = 0;
        for part in to.chunks_mut(SHORT) {
            let reply = self.0.call(Message {
                label,
                words: [length as u64, number, 0, 0],
            })?;
            check(reply)?;
            let bytes = bytes(reply.words);
            part.copy_from_slice(&bytes[..part.len()]);
            if let Some(end) = part.iter().position(|byte| *byte == 0) {
                return Ok(length + end);
            }
            length += part.len();
        }
        Ok(length)
    }

    pub fn forget(self) -> Result<(), Failure> {
        self.call(FORGET, [0; 4])
    }
}
