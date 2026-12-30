//! The list of users: who there is, what each may do, and how the file for it looks. The
//! service around this answers calls, and has the files.
//!
//! # The file
//!
//! ```text
//! next 1002
//! user me 1000 manages home plain
//! user bob 1001 home plain password $argon2id$v=19$m=19456,t=2,p=1$...
//! user eve 1002 home encrypted
//! ```
//!
//! `next` is the number of the next user, so that nobody gets that of someone who is gone. A
//! user without the word `password` has none, unless the home is encrypted: then the right
//! password is the one that opens the home, and it isn't in this file. A file that doesn't look
//! like this is a mistake as a whole. Otherwise a broken disk could turn a user with a password
//! into one without.
//!
//! Every new password encrypts the home. `home plain password` is from older versions, where a
//! password only guarded the login of a home that was there before.
//!
//! A home that gets encrypted at the next login is still `plain` in the file, because that's what
//! it is. What says so is another file, with the key: see [`Home::Moving`].

#![no_std]

extern crate alloc;

mod attempts;
mod password;
#[cfg(test)]
mod tests;

use accounts_protocol::{Answer, FIRST_NUMBER, Name, User};
use alloc::{
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::fmt::Write;

pub use attempts::Attempts;
pub use password::{Hash, SALT};

/// How many users there can be. The login screen has to show all of them.
pub const MAX_USERS: usize = 32;

/// How the files of a user are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Home {
    /// As a directory like any other.
    Plain,
    /// The same, but it moves to a container at the next login. The password is already the one
    /// that opens the key for that.
    Moving,
    /// In a container that only opens with the password.
    Encrypted,
}

impl Home {
    fn word(self) -> &'static str {
        match self {
            Self::Plain | Self::Moving => "plain",
            Self::Encrypted => "encrypted",
        }
    }

    fn new(word: &str) -> Option<Self> {
        let all = [Self::Plain, Self::Encrypted];
        all.into_iter().find(|home| home.word() == word)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub name: String,
    pub number: u32,
    /// May add and remove others.
    pub manages: bool,
    pub home: Home,
    pub password: Option<Hash>,
}

impl Account {
    pub fn user(&self) -> User {
        User {
            name: Name::new(&self.name),
            number: self.number,
            is_encrypted: self.is_encrypted(),
            used_recovery: false,
        }
    }

    pub fn is_encrypted(&self) -> bool {
        self.home == Home::Encrypted
    }

    /// Whether only the key for the home knows the password.
    pub fn has_key(&self) -> bool {
        self.home != Home::Plain
    }

    pub fn has_password(&self) -> bool {
        self.password.is_some() || self.has_key()
    }

    /// Whether someone with this password may log in. If the home has a key, only that can tell, so
    /// nobody gets in here.
    pub fn lets_in(&self, password: &[u8]) -> bool {
        match (&self.password, self.home) {
            (_, Home::Moving | Home::Encrypted) => false,
            (Some(hash), Home::Plain) => hash.fits(password),
            (None, Home::Plain) => password.is_empty(),
        }
    }
}

/// There is always at least one user, and one who manages the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accounts {
    next: u32,
    all: Vec<Account>,
}

/// The first line that makes no sense, counted from 1. After the last one, something is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Problem(pub usize);

impl Accounts {
    /// What a system starts with, and what every system was before there were accounts.
    pub fn first() -> Self {
        let user = User::first();
        Self {
            next: FIRST_NUMBER + 1,
            all: vec![Account {
                name: user.name.as_str().into(),
                number: user.number,
                manages: true,
                home: Home::Plain,
                password: None,
            }],
        }
    }

    pub fn all(&self) -> &[Account] {
        &self.all
    }

    pub fn find(&self, name: &str) -> Option<&Account> {
        self.all.iter().find(|account| account.name == name)
    }

    /// Who is there right after the start, without a login screen: the only user, if they have no
    /// password.
    pub fn without_asking(&self) -> Option<&Account> {
        match self.all.as_slice() {
            [only] if !only.has_password() => Some(only),
            _ => None,
        }
    }

    /// Whether this user may add and remove others, and change the programs for everyone.
    pub fn manages(&self, who: &str) -> bool {
        self.find(who).is_some_and(|account| account.manages)
    }

    /// Whether this user may do that right now. Without a password, anyone who sits down at the
    /// computer could.
    pub fn may_manage(&self, who: &str) -> Result<(), Answer> {
        match self.find(who) {
            Some(account) if !account.manages => Err(Answer::NotAllowed),
            Some(account) if !account.has_password() => Err(Answer::SetPasswordFirst),
            Some(_) => Ok(()),
            None => Err(Answer::NotAllowed),
        }
    }

    /// Whether `who` may add this one.
    pub fn may_add(&self, who: &str, name: &str) -> Result<(), Answer> {
        self.may_manage(who)?;
        if !Name::is_fine(name) {
            return Err(Answer::BadName);
        }
        if self.find(name).is_some() {
            return Err(Answer::Exists);
        }
        if self.all.len() == MAX_USERS || self.next == u32::MAX {
            return Err(Answer::TooMany);
        }
        Ok(())
    }

    pub fn add(
        &mut self,
        who: &str,
        name: &str,
        manages: bool,
        home: Home,
        password: Option<Hash>,
    ) -> Result<(), Answer> {
        self.may_add(who, name)?;
        if manages && password.is_none() && home == Home::Plain {
            return Err(Answer::NeedsPassword);
        }
        self.all.push(Account {
            name: name.into(),
            number: self.next,
            manages,
            home,
            password,
        });
        self.next += 1;
        Ok(())
    }

    /// `who` is the one who is logged in, so they can't remove themselves. That also means that
    /// someone who manages the others always stays.
    pub fn remove(&mut self, who: &str, name: &str) -> Result<Account, Answer> {
        self.may_manage(who)?;
        if who == name {
            return Err(Answer::IsHere);
        }
        let place = self.all.iter().position(|account| account.name == name);
        Ok(self.all.remove(place.ok_or(Answer::Unknown)?))
    }

    pub fn set_password(&mut self, who: &str, password: Option<Hash>) -> Result<(), Answer> {
        let mut all = self.all.iter_mut();
        let account = all.find(|account| account.name == who);
        account.ok_or(Answer::Unknown)?.password = password;
        Ok(())
    }

    /// With a key for the home, the password isn't in this list any more. While it still moves,
    /// an older one stays, so that older versions of Minux go on asking for that.
    pub fn set_home(&mut self, who: &str, home: Home) -> Result<(), Answer> {
        let mut all = self.all.iter_mut();
        let account = all.find(|account| account.name == who);
        let account = account.ok_or(Answer::Unknown)?;
        account.home = home;
        if home == Home::Encrypted {
            account.password = None;
        }
        Ok(())
    }

    pub fn write(&self) -> String {
        let mut text = String::new();
        // Writing to a string always works.
        let _ = writeln!(text, "next {}", self.next);
        for account in &self.all {
            let _ = write!(text, "user {} {}", account.name, account.number);
            if account.manages {
                text.push_str(" manages");
            }
            let _ = write!(text, " home {}", account.home.word());
            if let Some(hash) = &account.password {
                let _ = write!(text, " password {}", hash.as_str());
            }
            text.push('\n');
        }
        text
    }

    pub fn read(text: &str) -> Result<Self, Problem> {
        let mut lines = text.lines().enumerate();
        let next = lines
            .next()
            .and_then(|(_, line)| line.strip_prefix("next "));
        let next = next.and_then(number).ok_or(Problem(1))?;
        let mut all: Vec<Account> = Vec::new();
        for (i, line) in lines {
            let problem = Problem(i + 1);
            let account = read_account(line).ok_or(problem)?;
            let is_twice =
                |other: &Account| other.name == account.name || other.number == account.number;
            if account.number >= next || all.len() == MAX_USERS || all.iter().any(is_twice) {
                return Err(problem);
            }
            all.push(account);
        }
        // The end of the last line shows that nothing is cut off.
        if !text.ends_with('\n') || !all.iter().any(|account| account.manages) {
            return Err(Problem(text.lines().count() + 1));
        }
        Ok(Self { next, all })
    }
}

/// Only as this writes it.
fn number(text: &str) -> Option<u32> {
    let number: u32 = text.parse().ok()?;
    (number >= FIRST_NUMBER && number.to_string() == text).then_some(number)
}

fn read_account(line: &str) -> Option<Account> {
    let mut words = line.split(' ').peekable();
    if words.next()? != "user" {
        return None;
    }
    let name = words.next().filter(|name| Name::is_fine(name))?;
    let number = number(words.next()?)?;
    let manages = words.next_if_eq(&"manages").is_some();
    if words.next()? != "home" {
        return None;
    }
    let home = Home::new(words.next()?)?;
    let password = match words.next() {
        Some("password") => Some(Hash::read(words.next()?)?),
        Some(_) => return None,
        None => None,
    };
    // There can't be two passwords.
    if home == Home::Encrypted && password.is_some() {
        return None;
    }
    words.next().is_none().then(|| Account {
        name: name.into(),
        number,
        manages,
        home,
        password,
    })
}
