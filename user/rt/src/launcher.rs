//! How a panel or a menu asks the launcher for a program. It can only say a name. What the program
//! gets is up to its file of needs, and the one who asked gets nothing of it.
//!
//! A file manager can hand over one file with it. That's a capability for the file, and not a
//! path, so nobody can have a program open what they can't open themselves.
//!
//! It can also say in which directory a program starts, for a terminal. That's only a path: the
//! program can do there what it can do anyway. The same goes for a directory that a file manager
//! should show.

use crate::{Endpoint, Extra, Message};
use abi::{Error, rights};

/// Starts a program. The words are its name, with zeros after it.
const OPEN: u64 = 1;

/// The same with a file, whose grant comes along. The program starts once the launcher knows the
/// file's name, so the first word of the answer is a number for [`NAME`].
const OPEN_FILE: u64 = 2;
/// Adds the words to the file's name, or to the path of the directory, up to the first zero. That
/// starts the program. The number is in the label's upper half.
const NAME: u64 = 3;
/// The same as [`OPEN_FILE`] with the directory that the program starts in, and without a grant.
const OPEN_IN: u64 = 4;
/// The same as [`OPEN_IN`] with a directory that the program shows, as its argument.
const SHOW: u64 = 5;

/// The longest name of a file, in bytes.
pub const MAX_FILE_NAME: usize = 255;

/// The longest name of a program.
pub const MAX_NAME: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Answer {
    Started = 0,
    /// No program with a window has this name.
    Unknown,
    /// It can't start now, for example because there isn't enough memory.
    Failed,
    /// Its file of needs doesn't say that it opens files, or it would get files of the
    /// directory that it should start in. For a directory to show, it doesn't have that itself.
    TakesNoFile,
}

impl Answer {
    fn new(label: u64) -> Self {
        match label {
            0 => Self::Started,
            1 => Self::Unknown,
            3 => Self::TakesNoFile,
            _ => Self::Failed,
        }
    }
}

/// Text in the words of a message, with zeros after it.
fn words_of(text: &[u8]) -> [u64; 4] {
    let mut bytes = [0; MAX_NAME];
    bytes[..text.len()].copy_from_slice(text);
    let mut words = [0; 4];
    for (word, bytes) in words.iter_mut().zip(bytes.as_chunks().0) {
        *word = u64::from_le_bytes(*bytes);
    }
    words
}

fn text_of(words: [u64; 4]) -> [u8; MAX_NAME] {
    let mut bytes = [0; MAX_NAME];
    for (bytes, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
        *bytes = word.to_le_bytes();
    }
    bytes
}

/// Starts this program, whether it already runs or not.
pub fn open(launcher: Endpoint, name: &str) -> Result<Answer, Error> {
    if name.len() > MAX_NAME {
        return Ok(Answer::Unknown);
    }
    let words = words_of(name.as_bytes());
    let answer = launcher.call(Message { label: OPEN, words })?;
    Ok(Answer::new(answer.label))
}

/// Starts this program with a file. `grant` is for that file, and the program gets as much of it
/// as it needs. `file` is only its name, without a directory.
pub fn open_file(
    launcher: Endpoint,
    name: &str,
    grant: Endpoint,
    file: &[u8],
) -> Result<Answer, Error> {
    if name.len() > MAX_NAME {
        return Ok(Answer::Unknown);
    }
    let request = Message {
        label: OPEN_FILE,
        words: words_of(name.as_bytes()),
    };
    let extra = Extra {
        send: Some((grant.0, rights::SEND)),
        accept: false,
    };
    let answer = launcher.call_with(request, extra)?.message;
    say_rest(launcher, answer, file)
}

/// Starts this program in a directory, which is a path from the top.
pub fn open_in(launcher: Endpoint, name: &str, directory: &[u8]) -> Result<Answer, Error> {
    with_path(launcher, OPEN_IN, name, directory)
}

/// Starts this program to show a directory, which is a path from the top. It gets no right to it.
pub fn show(launcher: Endpoint, name: &str, directory: &[u8]) -> Result<Answer, Error> {
    with_path(launcher, SHOW, name, directory)
}

fn with_path(launcher: Endpoint, label: u64, name: &str, path: &[u8]) -> Result<Answer, Error> {
    if name.len() > MAX_NAME {
        return Ok(Answer::Unknown);
    }
    let answer = launcher.call(Message {
        label,
        words: words_of(name.as_bytes()),
    })?;
    say_rest(launcher, answer, path)
}

/// Says the name that the launcher waits for since this answer.
fn say_rest(launcher: Endpoint, mut answer: Message, text: &[u8]) -> Result<Answer, Error> {
    let number = answer.words[0];
    let mut left = text;
    while Answer::new(answer.label) == Answer::Started {
        let (piece, rest) = left.split_at(left.len().min(MAX_NAME));
        answer = launcher.call(Message {
            label: NAME | number << 32,
            words: words_of(piece),
        })?;
        // A full message has no zero, so the end comes in another one.
        if piece.len() < MAX_NAME {
            break;
        }
        left = rest;
    }
    Ok(Answer::new(answer.label))
}

/// What someone asks the launcher for.
pub enum Request {
    Open(Asked),
    /// The file's grant came with the message.
    OpenFile(Asked),
    /// The path of the directory comes next.
    OpenIn(Asked),
    /// The same.
    Show(Asked),
    /// More of a file's name, or of a path.
    Name {
        number: u32,
        text: [u8; MAX_NAME],
    },
}

impl Request {
    /// Returns nothing if the message asks for something else.
    pub fn new(message: Message) -> Option<Self> {
        let text = text_of(message.words);
        match message.label {
            OPEN => Some(Self::Open(Asked(text))),
            OPEN_FILE => Some(Self::OpenFile(Asked(text))),
            OPEN_IN => Some(Self::OpenIn(Asked(text))),
            SHOW => Some(Self::Show(Asked(text))),
            label if label & u64::from(u32::MAX) == NAME => Some(Self::Name {
                number: (label >> 32) as u32,
                text,
            }),
            _ => None,
        }
    }
}

/// The name of a program that someone asked for.
pub struct Asked([u8; MAX_NAME]);

impl Asked {
    /// Returns nothing if that can't be a name.
    pub fn name(&self) -> Option<&str> {
        let end = self.0.iter().position(|byte| *byte == 0);
        let name = str::from_utf8(&self.0[..end.unwrap_or(MAX_NAME)]).ok()?;
        let is_fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+');
        let starts_well = name.starts_with(|c: char| c.is_ascii_alphanumeric());
        (starts_well && name.chars().all(is_fine)).then_some(name)
    }
}
