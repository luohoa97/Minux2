//! The service for accounts. It keeps the list of users, checks passwords, and tells init who
//! is logged in. See [`rt::accounts`] for what others can ask, and `core` for the list itself.
//!
//! Nobody but this program can read the list, or say to init that someone is there. The login
//! screen can only bring the right password, and the user's own programs only get here if their
//! file of needs says so.

#![no_std]
#![no_main]

extern crate alloc;

mod files;

use abi::Error;
use accounts_core::{Accounts, Attempts, Hash, Home, SALT};
use alloc::{string::String, vec::Vec};
use core::num::NonZeroU32;
use files::Disk;
use rt::{
    Endpoint, Log, Message, Received,
    accounts::{
        ADD, Action, Answer, CHECK, CONFIRM, ENTER, FOR_USER, FORGET, LIST, LOG_OUT, LOGIN_SCREEN,
        Listed, MAX_PASSWORD, NEW, Name, PIECE, PROMPT, REMOVE, SET_PASSWORD, Sessions, User,
        flags, piece,
    },
    clock, random, reply,
    service::{self, CALLS, EXTRAS},
    shell::{MEMORY, SESSIONS, SPACE},
    start::capability,
};
use zeroize::Zeroize;

rt::entry!(main);

/// What init's service list grants first. It finds most of the rest by name.
const LOG: Log = Log(EXTRAS);
/// The directory with the list.
const OWN: Endpoint = Endpoint(EXTRAS + 1);
const HOMES: Endpoint = Endpoint(EXTRAS + 2);

/// How long this waits for init, which could be waiting for this program itself.
const MOMENT: NonZeroU32 = NonZeroU32::new(100).unwrap();
/// How long it then waits for calls, before it asks init again.
const PAUSE: NonZeroU32 = NonZeroU32::new(5).unwrap();

/// How long a yes counts, in milliseconds. The program that waits for it goes on at once.
const FRESH: u64 = 10_000;

fn main(_: usize) -> u64 {
    match run() {
        Ok(never) => match never {},
        Err(error) => {
            let _ = LOG.line(format_args!("accounts: can't go on: {error:?}"));
            1
        }
    }
}

fn run() -> Result<core::convert::Infallible, Error> {
    let (space, memory) = (capability(SPACE)?, capability(MEMORY)?);
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(space, memory, |_| {}) }?;
    let sessions = Sessions(Endpoint(capability(SESSIONS)?));
    let mut disk = Disk::new(OWN, HOMES, space, memory)?;
    let accounts = match disk.read() {
        Ok(accounts) => Some(accounts),
        Err(why) => {
            let _ = LOG.line(format_args!(
                "accounts: can't read the list of users: {why}"
            ));
            None
        }
    };
    // Someone is there already if this program crashed.
    let here = loop {
        match sessions.who(MOMENT) {
            Err(Error::TimedOut) => {}
            result => break result?,
        }
    };
    let mut service = Service {
        disk,
        accounts,
        here: here.map(|user| user.name),
        checked: None,
        confirmed: None,
        attempts: Attempts::default(),
        password: Password::default(),
        new: Password::default(),
        untold: false,
    };
    if service.here.is_none()
        && let Some(accounts) = &service.accounts
        && let Some(only) = accounts.without_asking()
    {
        service.here = Some(only.user().name);
        service.untold = true;
    }
    service::ready()?;
    loop {
        let request = if service.untold {
            match sessions.change(service.user(), MOMENT) {
                Err(Error::TimedOut) => {}
                result => {
                    if let Err(error) = result {
                        let _ = LOG.line(format_args!("accounts: init refuses: {error:?}"));
                    }
                    service.untold = false;
                    continue;
                }
            }
            match CALLS.recv_for(false, PAUSE) {
                Err(Error::TimedOut) => continue,
                request => request?,
            }
        } else {
            CALLS.recv()?
        };
        let answer = service.answer(&request);
        // The caller may be gone.
        let _ = reply(answer);
    }
}

/// Never stays in memory after it was used.
#[derive(Default)]
struct Password(Vec<u8>);

impl Password {
    fn add(&mut self, piece: &[u8]) -> Answer {
        if self.0.len() + piece.len() > MAX_PASSWORD {
            return Answer::TooLong;
        }
        // It must not move, because that would leave a copy behind.
        self.0.reserve_exact(MAX_PASSWORD - self.0.len());
        self.0.extend(piece);
        Answer::Done
    }
}

impl Drop for Password {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

struct Service {
    disk: Disk,
    /// Nothing if the list can't be read. Then nobody can log in, and nothing overwrites it.
    accounts: Option<Accounts>,
    /// Who is logged in.
    here: Option<Name>,
    /// Whose password the login screen just had.
    checked: Option<Name>,
    /// What the user said yes to in the prompt, and until when that counts.
    confirmed: Option<(Action, u64)>,
    attempts: Attempts,
    password: Password,
    new: Password,
    /// Whether init has yet to hear who is there.
    untold: bool,
}

impl Service {
    fn user(&self) -> Option<User> {
        let account = self.accounts.as_ref()?.find(self.here.as_ref()?.as_str());
        account.map(|account| account.user())
    }

    fn answer(&mut self, request: &Received) -> Message {
        let message = &request.message;
        let from = request.badge;
        if !matches!(from, LOGIN_SCREEN | FOR_USER | PROMPT) {
            return only(Answer::NotAllowed);
        }
        match message.label & 0xffff {
            LIST => return self.list(message.words[0]),
            PIECE => {
                let mut bytes = [0; 32];
                let to = match message.label & NEW {
                    0 => &mut self.password,
                    _ => &mut self.new,
                };
                let answer = match piece(message, &mut bytes) {
                    Some(length) => to.add(&bytes[..length]),
                    None => Answer::TooLong,
                };
                bytes.zeroize();
                return only(answer);
            }
            _ => {}
        }
        // All others use them up.
        let password = core::mem::take(&mut self.password);
        let new = core::mem::take(&mut self.new);
        let name = Name::from_words(message.words);
        let flags = message.words[2];
        let answer = match (message.label, from) {
            (FORGET, _) => Ok(()),
            (CHECK, LOGIN_SCREEN) => self.check(name, &password),
            (ENTER, LOGIN_SCREEN) => self.enter(),
            (CONFIRM, PROMPT) => self.confirm(message.words, &password),
            (LOG_OUT, FOR_USER) => self.log_out(),
            (SET_PASSWORD, FOR_USER) => self.set_password(&password, &new),
            (ADD, FOR_USER) => self.add(name.as_str(), &new, flags),
            (REMOVE, FOR_USER) => self.remove(name.as_str(), flags),
            _ => Err(Answer::NotAllowed),
        };
        only(answer.err().unwrap_or(Answer::Done))
    }

    fn list(&self, place: u64) -> Message {
        let mut all = self.accounts.iter().flat_map(|accounts| accounts.all());
        let Some(account) = all.nth(place as usize) else {
            return only(Answer::Unknown);
        };
        let user = account.user();
        let mut flags = 0;
        for (flag, is) in [
            (flags::MANAGES, account.manages),
            (flags::HAS_PASSWORD, account.password.is_some()),
            (flags::IS_HERE, self.here == Some(user.name)),
        ] {
            flags |= if is { flag } else { 0 };
        }
        Listed { user, flags }.message()
    }

    fn check(&mut self, name: Name, password: &Password) -> Result<(), Answer> {
        self.checked = None;
        self.is_user(name, password)?;
        self.checked = Some(name);
        Ok(())
    }

    /// The only place that decides whether someone is this user. All who ask share the same
    /// limit, and none of them learns how this knows.
    fn is_user(&mut self, name: Name, password: &Password) -> Result<(), Answer> {
        let accounts = self.accounts.as_ref().ok_or(Answer::Unknown)?;
        let account = accounts.find(name.as_str()).ok_or(Answer::Unknown)?;
        if !self.attempts.may_try(name, clock()) {
            return Err(Answer::TooOften);
        }
        if !account.lets_in(&password.0) {
            let _ = LOG.line(format_args!(
                "accounts: wrong password for {}",
                account.name
            ));
            self.attempts.was_wrong(name, clock());
            return Err(Answer::WrongPassword);
        }
        self.attempts.forget(name);
        Ok(())
    }

    fn confirm(&mut self, words: [u64; 4], password: &Password) -> Result<(), Answer> {
        self.confirmed = None;
        let action = Action::from_words(words).ok_or(Answer::BadName)?;
        self.is_user(self.here.ok_or(Answer::NotAllowed)?, password)?;
        self.confirmed = Some((action, clock() + FRESH));
        Ok(())
    }

    /// A yes counts once, and only for exactly this.
    fn needs_yes(&mut self, action: Action) -> Result<(), Answer> {
        if !action.is_dangerous() {
            return Ok(());
        }
        match self.confirmed.take() {
            Some((yes, until)) if yes == action && clock() < until => Ok(()),
            _ => Err(Answer::NotConfirmed),
        }
    }

    fn enter(&mut self) -> Result<(), Answer> {
        if self.here.is_some() {
            return Err(Answer::NotAllowed);
        }
        self.here = Some(self.checked.take().ok_or(Answer::NotAllowed)?);
        self.untold = true;
        Ok(())
    }

    fn log_out(&mut self) -> Result<(), Answer> {
        self.here.take().ok_or(Answer::NotAllowed)?;
        self.checked = None;
        self.confirmed = None;
        self.untold = true;
        Ok(())
    }

    /// The name of the one who asks. Their programs end when they log out, so it can be
    /// nobody else.
    fn caller(&self) -> Result<String, Answer> {
        let here = self.here.as_ref().ok_or(Answer::NotAllowed)?;
        Ok(here.as_str().into())
    }

    /// Changes the list on the disk first, and only then what this program goes by.
    fn change(
        &mut self,
        how: impl FnOnce(&mut Accounts) -> Result<(), Answer>,
    ) -> Result<(), Answer> {
        let mut accounts = self.accounts.clone().ok_or(Answer::NotSaved)?;
        how(&mut accounts)?;
        if let Err(why) = self.disk.write(&accounts) {
            let _ = LOG.line(format_args!("accounts: can't save the list: {why:?}"));
            return Err(Answer::NotSaved);
        }
        self.accounts = Some(accounts);
        Ok(())
    }

    fn set_password(&mut self, old: &Password, new: &Password) -> Result<(), Answer> {
        let who = self.caller()?;
        self.is_user(Name::new(&who), old)?;
        let hash = hash(new)?;
        // An encrypted home needs its key wrapped with the new password here, before the list
        // changes.
        self.change(|accounts| accounts.set_password(&who, hash))
    }

    fn add(&mut self, name: &str, password: &Password, flags: u64) -> Result<(), Answer> {
        let who = self.caller()?;
        let accounts = self.accounts.as_ref().ok_or(Answer::NotSaved)?;
        accounts.may_add(&who, name)?;
        let has_home = self.disk.has_home(name);
        if has_home && flags & flags::WITH_HOME == 0 {
            return Err(Answer::HomeExists);
        }
        self.needs_yes(Action {
            name: Name::new(name),
            what: ADD,
            flags,
        })?;
        let hash = hash(password)?;
        // An encrypted home gets made here instead.
        if !has_home && let Err(why) = self.disk.make_home(name) {
            let _ = LOG.line(format_args!("accounts: can't make a home: {why:?}"));
            return Err(Answer::NotSaved);
        }
        let manages = flags & flags::MANAGES != 0;
        let added = self.change(|accounts| accounts.add(&who, name, manages, Home::Plain, hash));
        if added.is_err() && !has_home {
            let _ = self.disk.remove_home(name);
        }
        added
    }

    fn remove(&mut self, name: &str, flags: u64) -> Result<(), Answer> {
        let who = self.caller()?;
        // Nobody gets asked about something that can't work.
        let mut accounts = self.accounts.clone().ok_or(Answer::NotSaved)?;
        accounts.remove(&who, name)?;
        let action = Action {
            name: Name::new(name),
            what: REMOVE,
            flags,
        };
        self.needs_yes(action)?;
        self.change(|accounts| accounts.remove(&who, name).map(|_| ()))?;
        self.attempts.forget(action.name);
        if flags & flags::WITH_HOME == 0 || !self.disk.has_home(name) {
            return Ok(());
        }
        self.disk.remove_home(name).map_err(|why| {
            let _ = LOG.line(format_args!("accounts: can't remove a home: {why:?}"));
            Answer::HomeStays
        })
    }
}

fn hash(password: &Password) -> Result<Option<Hash>, Answer> {
    if password.0.is_empty() {
        return Ok(None);
    }
    let mut salt = [0; SALT];
    let has_salt = random::fill(&mut salt).is_ok();
    let hash = has_salt.then(|| Hash::new(&password.0, &salt)).flatten();
    if hash.is_none() {
        let _ = LOG.line(format_args!("accounts: no random numbers or no memory"));
    }
    Ok(Some(hash.ok_or(Answer::NotSaved)?))
}

fn only(answer: Answer) -> Message {
    Message {
        label: answer as u64,
        ..Message::default()
    }
}
