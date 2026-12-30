//! How the service for accounts talks to the driver of the TPM. See `user/tpm/core` for what the
//! chip does.
//!
//! The main things to ask for are: to keep a secret, to get it back, and to forget it. An
//! answer and a secret have 32 bytes each, so they come in calls of their own before that. The
//! driver forgets both after the call that they are for.

use crate::{Endpoint, Message};
use abi::Error;
use core::num::NonZeroU32;

/// The environment variable that tells the driver which page of physical memory has the
/// registers. It's only there if the firmware says that there is a TPM.
pub const REGISTERS_PAGE: &str = "TPM_PAGE";

/// The words are the answer that someone needs to get the secret.
pub const ANSWER: u64 = 1;
/// The words are the secret.
pub const SECRET: u64 = 2;
/// Keeps the secret, and returns where in the first word.
pub const KEEP: u64 = 3;
/// Returns the secret from the place in the first word.
pub const GET: u64 = 4;
/// Destroys the one in the place in the first word.
pub const FORGET: u64 = 5;
/// Only says whether there is a TPM.
pub const IS_THERE: u64 = 6;
/// Returns how many wrong answers the chip counted, and how many are too many.
pub const WRONG: u64 = 7;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Answer {
    Done = 0,
    /// This computer has none.
    NoTpm,
    /// That isn't the answer for the secret.
    Wrong,
    /// There were too many wrong answers.
    LockedOut,
    /// There is nothing in this place.
    Missing,
    Failed,
}

impl Answer {
    fn new(label: u64) -> Self {
        let all = [
            Self::Done,
            Self::NoTpm,
            Self::Wrong,
            Self::LockedOut,
            Self::Missing,
        ];
        let mut all = all.into_iter();
        all.find(|answer| *answer as u64 == label)
            .unwrap_or(Self::Failed)
    }
}

pub fn words(bytes: &[u8; 32]) -> [u64; 4] {
    let words = bytes.as_chunks().0;
    core::array::from_fn(|i| u64::from_le_bytes(words[i]))
}

pub fn bytes(words: &[u64; 4], to: &mut [u8; 32]) {
    for (bytes, word) in to.as_chunks_mut().0.iter_mut().zip(words) {
        *bytes = word.to_le_bytes();
    }
}

/// The driver can take some seconds, but if it hangs, init starts it again.
const WITHIN: NonZeroU32 = NonZeroU32::new(30_000).unwrap();

/// The way to the driver.
#[derive(Clone, Copy)]
pub struct Tpm(pub Endpoint);

impl Tpm {
    fn ask(self, label: u64, words: [u64; 4]) -> Result<[u64; 4], Answer> {
        let reply = self.0.call_for(Message { label, words }, WITHIN);
        let reply = reply.map_err(|_: Error| Answer::Failed)?;
        match Answer::new(reply.label) {
            Answer::Done => Ok(reply.words),
            problem => Err(problem),
        }
    }

    /// An error means that nobody knows.
    pub fn is_there(self) -> Result<bool, Answer> {
        match self.ask(IS_THERE, [0; 4]) {
            Ok(_) => Ok(true),
            Err(Answer::NoTpm) => Ok(false),
            Err(problem) => Err(problem),
        }
    }

    pub fn wrong_answers(self) -> Result<[u64; 2], Answer> {
        let [counted, most, ..] = self.ask(WRONG, [0; 4])?;
        Ok([counted, most])
    }

    pub fn keep(self, answer: &[u8; 32], secret: &[u8; 32]) -> Result<u32, Answer> {
        self.ask(ANSWER, words(answer))?;
        self.ask(SECRET, words(secret))?;
        Ok(self.ask(KEEP, [0; 4])?[0] as u32)
    }

    pub fn get(self, place: u32, answer: &[u8; 32], secret: &mut [u8; 32]) -> Result<(), Answer> {
        self.ask(ANSWER, words(answer))?;
        bytes(&self.ask(GET, [place.into(), 0, 0, 0])?, secret);
        Ok(())
    }

    pub fn forget(self, place: u32) -> Result<(), Answer> {
        self.ask(FORGET, [place.into(), 0, 0, 0]).map(|_| ())
    }
}
