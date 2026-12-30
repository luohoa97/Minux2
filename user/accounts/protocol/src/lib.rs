//! Who uses the computer, and how they log in.
//!
//! A user is a name, a home in `/var/home`, and what init's service list
//! hands to those who are logged in. There is no user that may do everything. The number is
//! only for ported programs that expect one, and nothing here decides by it.
//!
//! The service with the role "accounts" keeps the list of users and checks passwords. It tells
//! init who is there, and init then starts the services that work for a user, with only that
//! user's home. When they log out, init ends all of those again.
//!
//! Passwords go to the service in pieces, see [`PIECE`], and it forgets them after the call
//! that they are for.

#![no_std]
#![forbid(unsafe_code)]

/// How long the name of a user can be.
pub const MAX_NAME: usize = 16;
/// How long a password can be, in bytes.
pub const MAX_PASSWORD: usize = 256;

/// The badge of a capability for a program that works for the user who is logged in.
/// Init's own badges are small numbers.
pub const FOR_USER: u64 = 1 << 62;
/// That of the login screen.
pub const LOGIN_SCREEN: u64 = 1 << 62 | 1;
/// That of the program that asks the user about [`Action`]s.
pub const PROMPT: u64 = 1 << 62 | 2;
/// That of the service with the encrypted home of the user who is logged in.
pub const HOME: u64 = 1 << 62 | 3;
/// That of a program that may only [`LOG_OUT`], see [`TO_LOG_OUT`].
pub const LOGS_OUT: u64 = 1 << 62 | 4;
/// That of the service that desktops ask to log out. It can do that and ask [`HERE`], and
/// nothing else.
pub const SESSION: u64 = 1 << 62 | 5;

/// That of the service with the programs for everyone. It can only ask [`MAY_CHANGE_PROGRAMS`]
/// and [`SAID_YES`].
pub const PROGRAMS: u64 = 1 << 62 | 6;

/// Adds to a password. The words are up to 32 bytes, the label's upper half says how many,
/// and [`NEW`] may be set too.
pub const PIECE: u64 = 1;
/// In the label of a [`PIECE`]: it's for the new password, not for the one of now.
pub const NEW: u64 = 1 << 16;
/// Forgets both passwords, before the first piece.
pub const FORGET: u64 = 2;
/// The first word is a number from 0 on. Returns the user in that place, as a [`User`] with [`flags`] in the last word. The
/// answer is [`Answer::Unknown`] after the last one.
pub const LIST: u64 = 3;
/// Only for the login screen: checks the password of the user with this name.
pub const CHECK: u64 = 4;
/// Only for the login screen: the user whose password was right last is logged in now.
pub const ENTER: u64 = 5;
/// The user who is logged in wants this [`Action`]. If they have a password, that says so, and
/// it can come from any program of theirs. Otherwise, only the prompt can say it.
pub const CONFIRM: u64 = 6;

/// Only for the service with the encrypted home: returns one [`PART`] of the user's name and
/// the key. The first word says which, from 0 on. After the last one, nobody can ask again
/// until the next login.
pub const HOME_KEY: u64 = 7;
/// How many bytes a [`HOME_KEY`] returns. The first part is the name with zeros behind it.
pub const PART: usize = 32;
/// The key for a home.
pub const KEY: usize = 64;

/// Returns a capability that can only [`LOG_OUT`], for a program that needs no more. Only who
/// has one [`FOR_USER`] can ask for that.
pub const TO_LOG_OUT: u64 = 8;

/// Only for [`SESSION`]: returns the [`User`] who is logged in, with a number in the last word
/// that is another one after each login. The answer is [`Answer::Unknown`] if nobody is.
pub const HERE: u64 = 9;

/// Only for [`PROGRAMS`]: whether the user who is logged in manages this computer, and so may
/// change which programs everyone has.
pub const MAY_CHANGE_PROGRAMS: u64 = 10;
/// Only for [`PROGRAMS`]: the same, and whether they just said yes to this [`Action`]. That yes
/// is used up then.
pub const SAID_YES: u64 = 11;

/// Returns how many seconds the user with this name has to wait, because of too many wrong
/// passwords, before one counts again. Usually that's 0.
pub const WAIT: u64 = 12;

/// Returns how many wrong passwords the TPM has counted, and with how many it takes none for a
/// while. The answer is [`Answer::Unknown`] if there is no TPM, or it doesn't say.
pub const TPM_COUNT: u64 = 13;

/// Only for the login screen, after [`ENTER`]: returns how much of the user's home is encrypted
/// by now, in percent. The answer is [`Answer::Unknown`] unless that's going on.
pub const MOVES: u64 = 14;

/// The others are for the user who is logged in. This ends their programs.
pub const LOG_OUT: u64 = 16;
/// Changes their own password. An empty one means none, which only works for a home that isn't
/// encrypted, and for someone who doesn't manage users. If the home isn't encrypted, it will be
/// at the next login. If that made a recovery key, it's in the words of the answer, see
/// [`Recovery`].
pub const SET_PASSWORD: u64 = 17;
/// Makes a user with this name and the new password. The third word is a [`flags`]. The answer is
/// like that to [`SET_PASSWORD`].
pub const ADD: u64 = 18;
/// Removes the user with this name. The third word is a [`flags`].
pub const REMOVE: u64 = 19;
/// Makes a new recovery key for the user's own home, for their password. The old one opens
/// nothing any more. The answer is like that to [`SET_PASSWORD`].
pub const NEW_RECOVERY: u64 = 20;

/// What [`ADD`], [`REMOVE`] and [`LIST`] can say about a user.
pub mod flags {
    /// May add and remove others.
    pub const MANAGES: u64 = 1 << 0;
    pub const HAS_PASSWORD: u64 = 1 << 1;
    /// The one who is logged in.
    pub const IS_HERE: u64 = 1 << 2;
    /// For [`ADD`]: takes over a home that is there already. For [`REMOVE`]: removes it too.
    pub const WITH_HOME: u64 = 1 << 3;
    /// The home is encrypted with the password.
    pub const ENCRYPTED: u64 = 1 << 4;
    /// The TPM has a part of the key for the home, and counts wrong passwords too.
    pub const HAS_TPM: u64 = 1 << 5;
    /// The home gets encrypted at the next login.
    pub const WILL_ENCRYPT: u64 = 1 << 6;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Answer {
    Done = 0,
    WrongPassword,
    /// This capability isn't for that, or this user may not do it.
    NotAllowed,
    Unknown,
    /// There is such a user already.
    Exists,
    /// There is a home with this name, but no user.
    HomeExists,
    BadName,
    TooLong,
    TooMany,
    /// It's the one who is logged in.
    IsHere,
    /// The disk is full or broken. Nothing changed.
    NotSaved,
    /// The user is gone, but not all of their files.
    HomeStays,
    /// The user has to say yes to this [`Action`] first, in the prompt.
    NotConfirmed,
    /// Too many wrong passwords. The next try only counts after a while, see [`WAIT`].
    TooOften,
    /// The home is encrypted or the user manages others, so there must be a password.
    NeedsPassword,
    /// The home needs a TPM that isn't there, or that doesn't know it. Only the recovery key
    /// opens it.
    NeedsRecovery,
    /// Whoever manages users must [set a password](SET_PASSWORD) before they do that.
    SetPasswordFirst,
    /// To encrypt a home, the disk needs room for a second copy of it for a while.
    NoRoom,
}

impl Answer {
    const ALL: [Self; 18] = [
        Self::Done,
        Self::WrongPassword,
        Self::NotAllowed,
        Self::Unknown,
        Self::Exists,
        Self::HomeExists,
        Self::BadName,
        Self::TooLong,
        Self::TooMany,
        Self::IsHere,
        Self::NotSaved,
        Self::HomeStays,
        Self::NotConfirmed,
        Self::TooOften,
        Self::NeedsPassword,
        Self::NeedsRecovery,
        Self::SetPasswordFirst,
        Self::NoRoom,
    ];

    pub fn new(label: u64) -> Self {
        let mut all = Self::ALL.into_iter();
        all.find(|answer| *answer as u64 == label)
            .unwrap_or(Self::NotAllowed)
    }
}

/// Opens an encrypted home without the TPM, and in place of the password wherever that's asked
/// for. It's random, and someone sees it only once, to write it down.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Recovery(pub [u8; 16]);

impl Recovery {
    /// How long its text is.
    pub const LENGTH: usize = 39;

    /// Eight groups of four hexadecimal digits, with a `-` between them.
    pub fn text(&self) -> [u8; Self::LENGTH] {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut text = [b'-'; Self::LENGTH];
        for (i, byte) in self.0.iter().enumerate() {
            let at = i * 2 + i / 2;
            text[at] = DIGITS[usize::from(byte >> 4)];
            text[at + 1] = DIGITS[usize::from(byte & 15)];
        }
        text
    }

    /// Reads one as people type it: also with capital letters, spaces, or without any `-`.
    pub fn read(text: &[u8]) -> Option<Self> {
        let mut key = [0; 16];
        let mut count = 0;
        for c in text.iter().filter(|c| !b"- ".contains(c)) {
            let digit = char::from(*c).to_digit(16)? as u8;
            let byte = key.get_mut(count / 2)?;
            *byte = *byte << 4 | digit;
            count += 1;
        }
        (count == 32).then_some(Self(key))
    }

    pub fn words(&self) -> [u64; 4] {
        let whole = u128::from_le_bytes(self.0);
        [whole as u64, (whole >> 64) as u64, 1, 0]
    }

    /// Nothing if there is none in the words.
    pub fn from_words([a, b, is_there, _]: [u64; 4]) -> Option<Self> {
        let whole = u128::from(a) | u128::from(b) << 64;
        (is_there == 1).then_some(Self(whole.to_le_bytes()))
    }
}

/// The name of a user, in the first two words of a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name([u8; MAX_NAME]);

impl Name {
    /// Cuts it off after [`MAX_NAME`] bytes. See [`is_fine`](Self::is_fine).
    pub fn new(name: &str) -> Self {
        let mut bytes = [0; MAX_NAME];
        for (to, from) in bytes.iter_mut().zip(name.bytes()) {
            *to = from;
        }
        Self(bytes)
    }

    pub fn from_words([a, b, ..]: [u64; 4]) -> Self {
        let mut bytes = [0; MAX_NAME];
        bytes[..8].copy_from_slice(&a.to_le_bytes());
        bytes[8..].copy_from_slice(&b.to_le_bytes());
        Self(bytes)
    }

    pub fn words(self) -> [u64; 2] {
        let whole = u128::from_le_bytes(self.0);
        [whole as u64, (whole >> 64) as u64]
    }

    /// Empty if it isn't text.
    pub fn as_str(&self) -> &str {
        let end = self.0.iter().position(|byte| *byte == 0);
        str::from_utf8(&self.0[..end.unwrap_or(MAX_NAME)]).unwrap_or("")
    }

    /// Whether a user can be called that. It's also the name of a directory.
    pub fn is_fine(name: &str) -> bool {
        let inside = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_".contains(c);
        name.len() <= MAX_NAME
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name.chars().all(inside)
    }
}

/// Something that a program may only do right after the user said yes, because it can't be
/// undone or gives away files or power.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    User {
        name: Name,
        /// [`ADD`] or [`REMOVE`].
        what: u64,
        flags: u64,
    },
    /// Installs a program for everyone, or removes it.
    Program { name: ProgramName, installs: bool },
}

/// In the last word of an [`Action`]: it's about a program. The words are its name then, which is
/// ASCII, so the first bit of each byte is free.
const PROGRAM: u64 = 1 << 63;
/// The same: it goes away.
const GOES: u64 = 1 << 55;

/// The name of a program from a `.hatpak`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramName([u8; 32]);

impl ProgramName {
    /// Nothing if no program can be called that.
    pub fn new(name: &str) -> Option<Self> {
        let is_plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
        let is_fine = name.bytes().next().is_some_and(is_plain)
            && name.bytes().all(|c| is_plain(c) || b"-.".contains(&c));
        let mut bytes = [0; 32];
        bytes
            .get_mut(..name.len())?
            .copy_from_slice(name.as_bytes());
        is_fine.then_some(Self(bytes))
    }

    pub fn as_str(&self) -> &str {
        let end = self.0.iter().position(|byte| *byte == 0);
        str::from_utf8(&self.0[..end.unwrap_or(self.0.len())]).unwrap_or("")
    }

    pub fn words(self) -> [u64; 4] {
        let bytes = self.0.as_chunks().0;
        core::array::from_fn(|i| u64::from_le_bytes(bytes[i]))
    }

    pub fn from_words(words: [u64; 4]) -> Option<Self> {
        let mut bytes = [0; 32];
        for (to, word) in bytes.as_chunks_mut().0.iter_mut().zip(words) {
            *to = word.to_le_bytes();
        }
        // Nothing may come after the first zero.
        let name = Self::new(Self(bytes).as_str())?;
        (name.0 == bytes).then_some(name)
    }
}

impl Action {
    /// Whether the user has to say yes.
    pub fn is_dangerous(&self) -> bool {
        match self {
            Self::User { what, flags, .. } => {
                *what != ADD || flags & (flags::MANAGES | flags::WITH_HOME) != 0
            }
            Self::Program { .. } => true,
        }
    }

    pub fn words(self) -> [u64; 4] {
        match self {
            Self::User { name, what, flags } => {
                let [a, b] = name.words();
                [a, b, what, flags]
            }
            Self::Program { name, installs } => {
                let [a, b, c, d] = name.words();
                [a, b, c, d | PROGRAM | if installs { 0 } else { GOES }]
            }
        }
    }

    pub fn from_words(words: [u64; 4]) -> Option<Self> {
        let [a, b, c, d] = words;
        if d & PROGRAM != 0 {
            let name = ProgramName::from_words([a, b, c, d & !(PROGRAM | GOES)])?;
            let installs = d & GOES == 0;
            return Some(Self::Program { name, installs });
        }
        let name = Name::from_words(words);
        let is_known = matches!(words[2], ADD | REMOVE) && Name::is_fine(name.as_str());
        is_known.then_some(Self::User {
            name,
            what: words[2],
            flags: words[3],
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct User {
    pub name: Name,
    pub number: u32,
    /// Whether the home is encrypted.
    pub is_encrypted: bool,
    /// Whether they logged in with the recovery key, and so should choose a new password.
    pub used_recovery: bool,
}

impl User {
    /// The one who is there if a system has no accounts. With accounts, it's the first one,
    /// has no password, and manages the others.
    pub fn first() -> Self {
        Self {
            name: Name::new("me"),
            number: FIRST_NUMBER,
            is_encrypted: false,
            used_recovery: false,
        }
    }

    pub fn words(self) -> [u64; 4] {
        let [a, b] = self.name.words();
        [
            a,
            b,
            u64::from(self.number)
                | u64::from(self.is_encrypted) << 32
                | u64::from(self.used_recovery) << 33,
            0,
        ]
    }

    pub fn from_words(words: [u64; 4]) -> Self {
        Self {
            name: Name::from_words(words),
            number: words[2] as u32,
            is_encrypted: words[2] >> 32 & 1 != 0,
            used_recovery: words[2] >> 33 & 1 != 0,
        }
    }
}

pub const FIRST_NUMBER: u32 = 1000;

/// Labels of the calls to init, with the capability that the service for accounts has. The
/// words of the first are a [`User`].
pub const BEGIN: u64 = 16;
pub const END: u64 = 17;
/// Returns the user who is logged in, or no name.
pub const WHO: u64 = 18;

#[cfg(test)]
mod tests;
