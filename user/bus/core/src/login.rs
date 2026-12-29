//! What programs say before their first message. On other systems, this proves who they are.
//! Here, the one who gave them the connection decided what they may do, so anything goes.

use crate::Misbehaved;
use alloc::{collections::VecDeque, vec::Vec};

/// Names the bus. There is only one, and it's no secret.
pub const ID: &str = "4d696e75782064657363746f70206275";
/// No line is longer.
const MAX_LINE: usize = 4096;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Login {
    /// A zero comes first.
    #[default]
    Zero,
    Lines,
    /// It may say that it's done now.
    Accepted,
    Done,
}

impl Login {
    pub fn is_done(self) -> bool {
        self == Self::Done
    }

    /// Takes whole lines, and leaves what comes after the last one.
    pub fn go_on(&mut self, from: &mut Vec<u8>, to: &mut VecDeque<u8>) -> Result<(), Misbehaved> {
        if *self == Self::Zero && !from.is_empty() {
            if from.remove(0) != 0 {
                return Err(Misbehaved);
            }
            *self = Self::Lines;
        }
        while !self.is_done()
            && let Some(end) = from.windows(2).position(|bytes| bytes == b"\r\n")
        {
            let line: Vec<u8> = from.drain(..end + 2).collect();
            let line = str::from_utf8(&line[..end]).map_err(|_| Misbehaved)?;
            let mut words = line.split(' ');
            match (words.next(), words.next()) {
                (Some("AUTH"), Some("EXTERNAL")) if words.next().is_some() => {
                    *self = Self::Accepted;
                    to.extend([b"OK ", ID.as_bytes(), b"\r\n"].concat());
                }
                // It wants to be asked first.
                (Some("AUTH"), Some("EXTERNAL")) => to.extend(b"DATA\r\n"),
                (Some("DATA"), _) => {
                    *self = Self::Accepted;
                    to.extend([b"OK ", ID.as_bytes(), b"\r\n"].concat());
                }
                (Some("AUTH" | "CANCEL" | "ERROR"), _) => {
                    *self = Self::Lines;
                    to.extend(b"REJECTED EXTERNAL\r\n");
                }
                (Some("BEGIN"), None) if *self == Self::Accepted => *self = Self::Done,
                (Some("BEGIN"), _) => return Err(Misbehaved),
                // Such as passing file descriptors.
                _ => to.extend(b"ERROR\r\n"),
            }
        }
        match self.is_done() || from.len() <= MAX_LINE {
            true => Ok(()),
            false => Err(Misbehaved),
        }
    }
}
