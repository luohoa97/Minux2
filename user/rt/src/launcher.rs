//! How a panel or a menu asks the launcher for a program. It can only say a name. What the program
//! gets is up to its file of needs, and the one who asked gets nothing of it.

use crate::{Endpoint, Message};
use abi::Error;

/// Starts a program. The words are its name, with zeros after it.
const OPEN: u64 = 1;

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
}

/// Starts this program, whether it already runs or not.
pub fn open(launcher: Endpoint, name: &str) -> Result<Answer, Error> {
    let mut bytes = [0; MAX_NAME];
    let Some(start) = bytes.get_mut(..name.len()) else {
        return Ok(Answer::Unknown);
    };
    start.copy_from_slice(name.as_bytes());
    let mut words = [0; 4];
    for (word, bytes) in words.iter_mut().zip(bytes.as_chunks().0) {
        *word = u64::from_le_bytes(*bytes);
    }
    let answer = launcher.call(Message { label: OPEN, words })?;
    Ok(match answer.label {
        0 => Answer::Started,
        1 => Answer::Unknown,
        _ => Answer::Failed,
    })
}

/// The name of a program that someone asked for.
pub struct Asked([u8; MAX_NAME]);

impl Asked {
    /// Returns nothing if the message asks for something else.
    pub fn new(message: Message) -> Option<Self> {
        let mut bytes = [0; MAX_NAME];
        for (bytes, word) in bytes.as_chunks_mut().0.iter_mut().zip(message.words) {
            *bytes = word.to_le_bytes();
        }
        (message.label == OPEN).then_some(Self(bytes))
    }

    /// Returns nothing if that can't be a name.
    pub fn name(&self) -> Option<&str> {
        let end = self.0.iter().position(|byte| *byte == 0);
        let name = str::from_utf8(&self.0[..end.unwrap_or(MAX_NAME)]).ok()?;
        let is_fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '+');
        let starts_well = name.starts_with(|c: char| c.is_ascii_alphanumeric());
        (starts_well && name.chars().all(is_fine)).then_some(name)
    }
}
