//! Asks the user in a terminal whether they want something that only they may decide, such as
//! removing a user. The service for accounts hears their yes, and lets it happen once. So the
//! program that uses this can't say yes by itself.

#![no_std]

use core::ffi::{c_int, c_void};
use minux_libc::text::Text;
use rt::{
    Endpoint,
    accounts::{Accounts, Action, Answer, Listed, MAX_PASSWORD, flags},
    permissions::{self, Confirmer},
    shell::CONFIRM,
    start::capability,
};
use zeroize::Zeroize;

unsafe extern "C" {
    fn read(file: c_int, to: *mut c_void, length: usize) -> isize;
    fn tcgetattr(file: c_int, modes: *mut Modes) -> c_int;
    fn tcsetattr(file: c_int, when: c_int, modes: *const Modes) -> c_int;
}

pub type Outcome = Result<(), &'static str>;

/// Whoever has a password types it. Without one, the system asks them in front of everything
/// else.
pub fn confirm(accounts: Accounts, action: Action, problems: Text) -> Outcome {
    if me(accounts)?.flags & flags::HAS_PASSWORD != 0 {
        let password = Password::ask("Your password: ", problems)?;
        return explain(accounts.confirm(action, password.bytes()));
    }
    let answer = capability(CONFIRM).and_then(|prompt| Confirmer(Endpoint(prompt)).ask(action));
    match answer {
        Ok(permissions::Answer::Allowed) => Ok(()),
        Ok(_) => Err("you didn't allow that, so nothing changed"),
        // Nothing here can get the user asked.
        Err(_) => explain(Ok(Answer::NotConfirmed)),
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
        Ok(Answer::NotConfirmed) => "nothing here can ask you whether you want that",
        Ok(Answer::TooOften) => {
            "too many wrong passwords. Try it again in a few minutes, at most 15. If the TPM is locked, the recovery key still works"
        }
        Ok(Answer::HomeStays) => "the user is gone, but some of their files are still there",
        Ok(Answer::NeedsPassword) => "your files are encrypted, so there must be a password",
        Ok(Answer::NeedsRecovery) => {
            "this computer's TPM has no key for these files. Type the recovery key as the password"
        }
        Err(_) => "the service for accounts doesn't answer",
    })
}
