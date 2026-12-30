//! How to talk to the service for accounts, and that one to init.

use crate::{Endpoint, Extra, Message};
use abi::Error;
pub use accounts_protocol::*;
use core::num::NonZeroU32;

/// The environment variable that a login screen has if the last login ended because the user's
/// encrypted home couldn't be used.
pub const LOST_HOME: &str = "LOST_HOME";
/// The one that a user's programs have if they logged in with the recovery key. Then they should
/// choose a new password, because they may not know the old one.
pub const USED_RECOVERY: &str = "USED_RECOVERY";

/// What [`LIST`] says about one user.
#[derive(Clone, Copy, Debug)]
pub struct Listed {
    pub user: User,
    /// As in [`flags`].
    pub flags: u64,
}

impl Listed {
    pub fn message(self) -> Message {
        let mut words = self.user.words();
        words[3] = self.flags;
        Message {
            label: Answer::Done as u64,
            words,
        }
    }
}

/// The way to the service for programs.
#[derive(Clone, Copy)]
pub struct Accounts(pub Endpoint);

impl Accounts {
    fn ask(self, label: u64, words: [u64; 4]) -> Result<Answer, Error> {
        Ok(Answer::new(self.0.call(Message { label, words })?.label))
    }

    pub fn list(self) -> impl Iterator<Item = Listed> {
        (0..).map_while(move |i| {
            let words = [i, 0, 0, 0];
            let reply = self.0.call(Message { label: LIST, words }).ok()?;
            (reply.label == Answer::Done as u64).then(|| Listed {
                user: User::from_words(reply.words),
                flags: reply.words[3],
            })
        })
    }

    /// Who is logged in, and the number of that login. Only for [`SESSION`].
    pub fn here(self) -> Result<Option<(User, u64)>, Error> {
        let reply = self.0.call(Message {
            label: HERE,
            ..Message::default()
        })?;
        let is_there = Answer::new(reply.label) == Answer::Done;
        Ok(is_there.then(|| (User::from_words(reply.words), reply.words[3])))
    }

    fn send(self, password: &[u8], new: u64) -> Result<Answer, Error> {
        for piece in password.chunks(32) {
            let mut bytes = [0; 32];
            bytes[..piece.len()].copy_from_slice(piece);
            let words = bytes.as_chunks().0;
            let words = core::array::from_fn(|i| u64::from_le_bytes(words[i]));
            let label = PIECE | new | (piece.len() as u64) << 32;
            let answer = self.ask(label, words)?;
            if answer != Answer::Done {
                return Ok(answer);
            }
        }
        Ok(Answer::Done)
    }

    /// Sends passwords, and then what they are for.
    fn ask_with(
        self,
        old: &[u8],
        new: &[u8],
        label: u64,
        words: [u64; 4],
    ) -> Result<Answer, Error> {
        Ok(self.ask_for_more(old, new, label, words)?.0)
    }

    /// The same if there can be a recovery key in the answer.
    fn ask_for_more(
        self,
        old: &[u8],
        new: &[u8],
        label: u64,
        words: [u64; 4],
    ) -> Result<(Answer, Option<Recovery>), Error> {
        self.ask(FORGET, [0; 4])?;
        for (password, which) in [(old, 0), (new, NEW)] {
            let answer = self.send(password, which)?;
            if answer != Answer::Done {
                return Ok((answer, None));
            }
        }
        let reply = self.0.call(Message { label, words })?;
        Ok((Answer::new(reply.label), Recovery::from_words(reply.words)))
    }

    /// Takes a moment, because it has to be slow for those who guess.
    pub fn check(self, name: Name, password: &[u8]) -> Result<Answer, Error> {
        let [a, b] = name.words();
        self.ask_with(password, &[], CHECK, [a, b, 0, 0])
    }

    /// How many wrong passwords the TPM counted, and how many are too many.
    pub fn tpm_count(self) -> Result<Option<[u64; 2]>, Error> {
        let reply = self.0.call(Message {
            label: TPM_COUNT,
            ..Message::default()
        })?;
        let is_known = Answer::new(reply.label) == Answer::Done;
        Ok(is_known.then(|| [reply.words[0], reply.words[1]]))
    }

    /// How many seconds it takes until a password of this user counts again.
    pub fn wait(self, name: Name) -> Result<u64, Error> {
        let [a, b] = name.words();
        let words = [a, b, 0, 0];
        let reply = self.0.call(Message { label: WAIT, words })?;
        let is_known = Answer::new(reply.label) == Answer::Done;
        Ok(if is_known { reply.words[0] } else { 0 })
    }

    /// Whether the one with this password is the user who is logged in, and wants this. The
    /// service then lets that happen once.
    pub fn confirm(self, action: Action, password: &[u8]) -> Result<Answer, Error> {
        self.ask_with(password, &[], CONFIRM, action.words())
    }

    /// Whether the user may change the programs for everyone. Only for [`PROGRAMS`], and so is
    /// the next one.
    pub fn may_change_programs(self) -> Result<Answer, Error> {
        self.ask(MAY_CHANGE_PROGRAMS, [0; 4])
    }

    /// The same, and whether they just said yes to this. That works once.
    pub fn said_yes(self, action: Action) -> Result<Answer, Error> {
        self.ask(SAID_YES, action.words())
    }

    pub fn enter(self) -> Result<Answer, Error> {
        self.ask(ENTER, [0; 4])
    }

    /// How much of the home of the user who just entered is encrypted by now, in percent. Nothing
    /// if that isn't going on, and then init starts the desktop.
    pub fn moves(self) -> Result<Option<u64>, Error> {
        let reply = self.0.call(Message {
            label: MOVES,
            ..Message::default()
        })?;
        let is_moving = Answer::new(reply.label) == Answer::Done;
        Ok(is_moving.then_some(reply.words[0]))
    }

    pub fn log_out(self) -> Result<Answer, Error> {
        self.ask(LOG_OUT, [0; 4])
    }

    /// Returns a capability for a program that may only do that. Delete it once it's used.
    pub fn only_to_log_out(self) -> Result<u64, Error> {
        let request = Message {
            label: TO_LOG_OUT,
            ..Message::default()
        };
        let extra = Extra {
            send: None,
            accept: true,
        };
        let reply = self.0.call_with(request, extra)?;
        reply.capability.ok_or(Error::MissingRight)
    }

    /// The user has to see the recovery key if there is one, because nobody ever shows it again.
    pub fn set_password(self, old: &[u8], new: &[u8]) -> Result<(Answer, Option<Recovery>), Error> {
        self.ask_for_more(old, new, SET_PASSWORD, [0; 4])
    }

    /// Makes a new recovery key, which the user has to see too. The old one opens nothing any more.
    pub fn new_recovery(self, password: &[u8]) -> Result<(Answer, Option<Recovery>), Error> {
        self.ask_for_more(password, &[], NEW_RECOVERY, [0; 4])
    }

    /// As with [`set_password`](Self::set_password), there can be a recovery key.
    pub fn add(
        self,
        name: Name,
        password: &[u8],
        flags: u64,
    ) -> Result<(Answer, Option<Recovery>), Error> {
        let [a, b] = name.words();
        self.ask_for_more(&[], password, ADD, [a, b, flags, 0])
    }

    pub fn remove(self, name: Name, flags: u64) -> Result<Answer, Error> {
        let [a, b] = name.words();
        self.ask(REMOVE, [a, b, flags, 0])
    }
}

/// Asks for the user's name and the key for the encrypted home, which goes to `key`. The
/// service forgets the key after that, so this works once for each login.
pub fn home_key(accounts: Endpoint, key: &mut [u8; KEY]) -> Result<Name, Error> {
    const { assert!(KEY.is_multiple_of(PART)) };
    let part = |i: usize| {
        let request = Message {
            label: HOME_KEY,
            words: [i as u64, 0, 0, 0],
        };
        let reply = accounts.call(request)?;
        match Answer::new(reply.label) {
            Answer::Done => Ok(reply.words),
            _ => Err(Error::MissingRight),
        }
    };
    let name = Name::from_words(part(0)?);
    for (i, part_of_key) in key.chunks_mut(PART).enumerate() {
        let words = part(1 + i)?;
        for (bytes, word) in part_of_key.chunks_mut(8).zip(words) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
    }
    Ok(name)
}

/// The bytes of a [`PIECE`]. Nothing if there can't be so many.
pub fn piece(message: &Message, to: &mut [u8; 32]) -> Option<usize> {
    for (bytes, word) in to.as_chunks_mut().0.iter_mut().zip(message.words) {
        *bytes = word.to_le_bytes();
    }
    let length = (message.label >> 32) as usize;
    (length <= to.len()).then_some(length)
}

/// Init's side of [`BEGIN`].
pub fn user_in(message: Message) -> Option<User> {
    let user = User::from_words(message.words);
    Name::is_fine(user.name.as_str()).then_some(user)
}

/// Init's answer to [`WHO`].
pub fn who_is_there(user: Option<User>) -> Message {
    Message {
        label: 0,
        words: user.map_or([0; 4], User::words),
    }
}

/// Tells init who is logged in.
#[derive(Clone, Copy)]
pub struct Sessions(pub Endpoint);

impl Sessions {
    /// Gives up after a moment, because init may be waiting for an answer from this program.
    /// Then it has to answer calls and try again.
    pub fn change(self, user: Option<User>, limit: NonZeroU32) -> Result<(), Error> {
        let (label, words) = match user {
            Some(user) => (BEGIN, user.words()),
            None => (END, [0; 4]),
        };
        let reply = self.0.call_for(Message { label, words }, limit)?;
        match reply.label {
            0 => Ok(()),
            _ => Err(Error::BadArgument),
        }
    }

    pub fn who(self, limit: NonZeroU32) -> Result<Option<User>, Error> {
        let message = Message {
            label: WHO,
            ..Message::default()
        };
        let reply = self.0.call_for(message, limit)?;
        Ok(user_in(reply))
    }
}
