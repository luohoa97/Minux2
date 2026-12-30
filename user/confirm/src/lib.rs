//! Asks the user in a terminal whether they want something that only they may decide, such as
//! removing a user. The service for accounts checks their password, and lets it happen once. So
//! the program that uses this can't say yes by itself.
//!
//! Also asks for new passwords, because whoever manages the computer must have one before they
//! can do that.

#![no_std]

use core::ffi::{c_int, c_void};
use minux_libc::text::Text;
use rt::accounts::{Accounts, Action, Answer, Listed, MAX_PASSWORD, Name, Recovery, flags};
use zeroize::Zeroize;

unsafe extern "C" {
    fn read(file: c_int, to: *mut c_void, length: usize) -> isize;
    fn tcgetattr(file: c_int, modes: *mut Modes) -> c_int;
    fn tcsetattr(file: c_int, when: c_int, modes: *const Modes) -> c_int;
}

pub type Outcome = Result<(), &'static str>;

pub const ENCRYPTS: &str =
    "The password encrypts the user's files. Whoever loses it and the recovery key
can never read them again, and Minux can't help. So write both down.
";

const RECOVERS: &str = "
Write this down now, on paper, and not on this computer. It won't show again:

    ";
const RECOVERS_WHO: &str = "\n\nThis is the recovery key of ";
const RECOVERS_WHEN: &str = ". Type it in place of the password
if that gets lost, or if this computer's TPM breaks.
It opens the files alone, so keep it secret.
";

const FIRST: &str = "You manage this computer, so you need a password before you can do that.
Otherwise anyone who sits down here could.
";

/// What a new password means for a home that isn't encrypted yet.
pub const AT_NEXT_LOGIN: &str = "
Minux encrypts your files at the next login. It copies all of them first, so
that can take a few minutes.
";

/// The user's password, for [`confirm`]. If they manage the computer and have none, they choose
/// one now. Returns nothing if they already had one.
pub fn first_password(
    accounts: Accounts,
    problems: Text,
) -> Result<Option<Password>, &'static str> {
    let me = me(accounts)?;
    if me.flags & flags::MANAGES == 0 || me.flags & flags::HAS_PASSWORD != 0 {
        return Ok(None);
    }
    let _ = problems.print(FIRST.as_bytes());
    let _ = problems.print(ENCRYPTS.as_bytes());
    let new = Password::new("New password: ", problems)?;
    let (answer, recovery) = accounts.set_password(&[], new.bytes()).map_err(|_| GONE)?;
    explain(Ok(answer))?;
    show_recovery(me.user.name, recovery, problems);
    let _ = problems.print(AT_NEXT_LOGIN.as_bytes());
    let _ = problems.print(b"\n");
    Ok(Some(new))
}

/// The user types their password, unless they just chose it.
pub fn confirm(
    accounts: Accounts,
    action: Action,
    known: Option<&Password>,
    problems: Text,
) -> Outcome {
    let typed = match known {
        Some(_) => Password::EMPTY,
        None => Password::ask("Your password: ", problems)?,
    };
    let password = known.unwrap_or(&typed);
    explain(accounts.confirm(action, password.bytes()))
}

/// Nobody can ever show it again.
pub fn show_recovery(of: Name, recovery: Option<Recovery>, problems: Text) {
    if let Some(recovery) = recovery {
        for part in [
            RECOVERS.as_bytes(),
            &recovery.text(),
            RECOVERS_WHO.as_bytes(),
            of.as_str().as_bytes(),
            RECOVERS_WHEN.as_bytes(),
        ] {
            let _ = problems.print(part);
        }
    }
}

/// The user who is logged in.
pub fn me(accounts: Accounts) -> Result<Listed, &'static str> {
    let mut all = accounts.list();
    let me = all.find(|listed| listed.flags & flags::IS_HERE != 0);
    me.ok_or("nobody is logged in")
}

pub struct Password {
    bytes: [u8; MAX_PASSWORD],
    length: usize,
}

impl Password {
    pub const EMPTY: Self = Self {
        bytes: [0; MAX_PASSWORD],
        length: 0,
    };

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    /// Asks for a new one, twice.
    pub fn new(question: &str, problems: Text) -> Result<Self, &'static str> {
        let new = Self::ask(question, problems)?;
        let again = Self::ask("The same again: ", problems)?;
        match new.bytes() == again.bytes() {
            true => Ok(new),
            false => Err("these are two different passwords, so nothing changed"),
        }
    }

    /// Reads a line that shows. Returns whether it's this one.
    pub fn is_typed(answer: &str, question: &str, problems: Text) -> bool {
        let _ = problems.print(question.as_bytes());
        Self::read().is_ok_and(|typed| typed.bytes() == answer.as_bytes())
    }

    /// Reads a line that doesn't show.
    pub fn ask(question: &str, problems: Text) -> Result<Self, &'static str> {
        let _ = problems.print(question.as_bytes());
        let hidden = Hidden::new();
        let password = Self::read();
        drop(hidden);
        let _ = problems.print(b"\n");
        password
    }

    fn read() -> Result<Self, &'static str> {
        let mut password = Self::EMPTY;
        loop {
            let mut byte = 0u8;
            // SAFETY: there is room for one byte.
            match unsafe { read(0, (&raw mut byte).cast(), 1) } {
                1 if byte == b'\n' => return Ok(password),
                1 => {}
                _ => return Err("there was no password, so nothing changed"),
            }
            let place = password.bytes.get_mut(password.length);
            *place.ok_or("this password is too long")? = byte;
            password.length += 1;
        }
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

/// `struct termios`.
#[derive(Clone, Copy)]
#[repr(C)]
struct Modes {
    flags: [u32; 4],
    others: [u32; 11],
}

/// While this is there, the terminal doesn't show what someone types.
struct Hidden(Option<Modes>);

impl Hidden {
    fn new() -> Self {
        /// In the last of the flags.
        const ECHO: u32 = 0o10;
        let mut modes = Modes {
            flags: [0; 4],
            others: [0; 11],
        };
        // SAFETY: there is room for them.
        if unsafe { tcgetattr(0, &raw mut modes) } != 0 {
            // Another program or a file says the password.
            return Self(None);
        }
        let before = modes;
        modes.flags[3] &= !ECHO;
        // SAFETY: these are modes.
        unsafe { tcsetattr(0, 0, &raw const modes) };
        Self(Some(before))
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        if let Some(before) = &self.0 {
            // SAFETY: these are modes.
            unsafe { tcsetattr(0, 0, before) };
        }
    }
}

/// What the user should read about an answer.
pub fn explain(answer: Result<Answer, abi::Error>) -> Outcome {
    Err(match answer {
        Ok(Answer::Done) => return Ok(()),
        Ok(Answer::WrongPassword) => "wrong password",
        Ok(Answer::NotAllowed) => "only someone who manages users may do that",
        Ok(Answer::Unknown) => "there is no such user",
        Ok(Answer::Exists) => "there is a user with this name already",
        Ok(Answer::HomeExists) => {
            "there is a home with this name already. To hand it to this user, add --with-home"
        }
        Ok(Answer::BadName) => {
            "a name has up to 16 of a to z, 0 to 9, - and _, and starts with a letter"
        }
        Ok(Answer::TooLong) => "this password is too long",
        Ok(Answer::TooMany) => "there are too many users",
        Ok(Answer::IsHere) => "you can't remove yourself",
        Ok(Answer::NotSaved) => "the disk doesn't take that, so nothing changed",
        Ok(Answer::NotConfirmed) => "you didn't confirm that, so nothing changed",
        Ok(Answer::TooOften) => {
            "too many wrong passwords. Try it again in a few minutes, at most 15. If the TPM is locked, the recovery key still works"
        }
        Ok(Answer::HomeStays) => "the user is gone, but some of their files are still there",
        Ok(Answer::NeedsPassword) => {
            "there must be a password for encrypted files, and for everyone who manages users"
        }
        Ok(Answer::SetPasswordFirst) => {
            "you manage this computer, so you need a password first. Run: user password"
        }
        Ok(Answer::NoRoom) => {
            "the disk has too little room for this, so nothing changed. Encrypting files takes as much again as they have, until the old ones are gone"
        }
        Ok(Answer::NeedsRecovery) => {
            "this computer's TPM has no key for these files. Type the recovery key as the password"
        }
        Err(_) => GONE,
    })
}

const GONE: &str = "the service for accounts doesn't answer";
