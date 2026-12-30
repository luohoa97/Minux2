//! The service for accounts. It keeps the list of users, checks passwords, and tells init who
//! is logged in. See [`rt::accounts`] for what others can ask, and `core` for the list itself.
//!
//! Nobody but this program can read the list, or say to init that someone is there. The login
//! screen can only bring the right password, and the user's own programs only get here if their
//! file of needs says so.
//!
//! A user with a password gets an encrypted home. The password unlocks the key for it, and
//! this program keeps that only until the service with the home asked for it, which is right
//! after the login.

#![no_std]
#![no_main]

extern crate alloc;

mod files;

use abi::{Error, rights};
use accounts_core::{Accounts, Attempts, Hash, Home, SALT};
use alloc::{boxed::Box, string::String, vec::Vec};
use core::num::NonZeroU32;
use files::Disk;
use homes::{Key, Problem};
use rt::{
    Endpoint, Extra, Log, Message, Received,
    accounts::{
        ADD, Action, Answer, CHECK, CONFIRM, ENTER, FOR_USER, FORGET, HERE, HOME, HOME_KEY, LIST,
        LOG_OUT, LOGIN_SCREEN, LOGS_OUT, Listed, MAX_PASSWORD, MAY_CHANGE_PROGRAMS, NEW, Name,
        PART, PIECE, PROGRAMS, PROMPT, REMOVE, Recovery, SAID_YES, SESSION, SET_PASSWORD, Sessions,
        TO_LOG_OUT, TPM_COUNT, User, WAIT, flags, piece,
    },
    clock,
    object::{copy, delete},
    random, reply, reply_with,
    service::{self, CALLS, EXTRAS},
    shell::{ENDPOINT, MEMORY, SESSIONS, SPACE, TPM},
    start::capability,
    tpm::Tpm,
};
use zeroize::Zeroize;

rt::entry!(main);

/// What init's service list grants first. It finds most of the rest by name.
const LOG: Log = Log(EXTRAS);
/// The directory with the list.
const OWN: Endpoint = Endpoint(EXTRAS + 1);
const HOMES: Endpoint = Endpoint(EXTRAS + 2);
const CONTAINERS: Endpoint = Endpoint(EXTRAS + 3);
/// All pictures for users, and those that they have.
const PICTURES: [Endpoint; 2] = [Endpoint(EXTRAS + 4), Endpoint(EXTRAS + 5)];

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
    let endpoint = capability(ENDPOINT)?;
    let sessions = Sessions(Endpoint(capability(SESSIONS)?));
    let tpm = capability(TPM).ok().map(|tpm| Tpm(Endpoint(tpm)));
    let mut disk = Disk::new(OWN, HOMES, CONTAINERS, PICTURES, tpm, space, memory)?;
    let accounts = match disk.read() {
        Ok(accounts) => Some(accounts),
        Err(why) => {
            let _ = LOG.line(format_args!(
                "accounts: can't read the list of users: {why}"
            ));
            None
        }
    };
    // Without the counts, everyone gets their first tries again. Letting nobody in instead
    // would lock out the user because of a broken file.
    let attempts = disk.read_wrong().unwrap_or_else(|| {
        let _ = LOG.line(format_args!("accounts: can't read the wrong passwords"));
        Attempts::default()
    });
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
        key: None,
        checked: None,
        confirmed: None,
        attempts,
        password: Password::default(),
        new: Password::default(),
        untold: false,
        logins: 0,
    };
    if service.here.is_none()
        && let Some(accounts) = &service.accounts
        && let Some(only) = accounts.without_asking()
    {
        service.here = Some(only.user().name);
        service.untold = true;
    }
    service.give_pictures();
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
        if (request.badge, request.message.label) == (FOR_USER, TO_LOG_OUT) {
            hand_out(endpoint)?;
            continue;
        }
        let answer = service.answer(&request);
        // The caller may be gone.
        let _ = reply(answer);
        // This program goes on after the user logged out.
        rt::wipe_stack();
    }
}

/// Answers with a capability that can only log out.
fn hand_out(endpoint: u64) -> Result<(), Error> {
    // Whoever starts a program hands it on.
    const HAND_ON: u8 = rights::SEND | rights::GRANT;
    let new = copy(endpoint, HAND_ON, LOGS_OUT)?;
    let extra = Extra {
        send: Some((new, HAND_ON)),
        accept: false,
    };
    // The caller may be gone.
    let _ = reply_with(only(Answer::Done), extra);
    delete(new)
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
    /// The key for their home, if that's encrypted and nobody asked for it yet.
    key: Option<Box<Key>>,
    /// Whose password the login screen just had, and the key for that home. It's in a box, because
    /// moving it would leave a copy behind.
    checked: Option<(Name, Option<Box<Key>>)>,
    /// What the user said yes to in the prompt, and until when that counts.
    confirmed: Option<(Action, u64)>,
    attempts: Attempts,
    password: Password,
    new: Password,
    /// Whether init has yet to hear who is there.
    untold: bool,
    /// Counts the logins since this program started.
    logins: u64,
}

impl Service {
    fn user(&self) -> Option<User> {
        let account = self.accounts.as_ref()?.find(self.here.as_ref()?.as_str());
        account.map(|account| account.user())
    }

    /// Everyone has one, also those who were there before there were any.
    fn give_pictures(&mut self) {
        for account in self.accounts.iter().flat_map(|accounts| accounts.all()) {
            if let Err(why) = self.disk.give_picture(&account.name, account.number) {
                let name = &account.name;
                let _ = LOG.line(format_args!("accounts: no picture for {name}: {why:?}"));
            }
        }
    }

    fn answer(&mut self, request: &Received) -> Message {
        let message = &request.message;
        if request.badge == HOME && message.label == HOME_KEY {
            return self.give_key(message.words[0] as usize);
        }
        let from = request.badge;
        if from == SESSION && message.label == HERE {
            return self.who_is_here();
        }
        if matches!(from, LOGS_OUT | SESSION) && message.label == LOG_OUT {
            return only(self.log_out().err().unwrap_or(Answer::Done));
        }
        if from == PROGRAMS {
            let answer = match message.label {
                MAY_CHANGE_PROGRAMS => self.manages(),
                SAID_YES => self.changes_programs(message.words),
                _ => Err(Answer::NotAllowed),
            };
            return only(answer.err().unwrap_or(Answer::Done));
        }
        if !matches!(from, LOGIN_SCREEN | FOR_USER | PROMPT) {
            return only(Answer::NotAllowed);
        }
        match message.label & 0xffff {
            LIST => return self.list(message.words[0]),
            TPM_COUNT => {
                return match self.disk.tpm_count() {
                    Some([counted, most]) => Message {
                        label: Answer::Done as u64,
                        words: [counted, most, 0, 0],
                    },
                    None => only(Answer::Unknown),
                };
            }
            WAIT => {
                let left = self.attempts.left(Name::from_words(message.words), clock());
                return Message {
                    label: Answer::Done as u64,
                    words: [left.div_ceil(1000), 0, 0, 0],
                };
            }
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
        let with_recovery = match (message.label, from) {
            (SET_PASSWORD, FOR_USER) => Some(self.set_password(&password, &new)),
            (ADD, FOR_USER) => Some(self.add(name.as_str(), &new, flags)),
            _ => None,
        };
        if let Some(result) = with_recovery {
            return match result {
                Ok(Some(recovery)) => Message {
                    label: Answer::Done as u64,
                    words: recovery.words(),
                },
                result => only(result.err().unwrap_or(Answer::Done)),
            };
        }
        let answer = match (message.label, from) {
            (FORGET, _) => Ok(()),
            (CHECK, LOGIN_SCREEN) => self.check(name, &password),
            (ENTER, LOGIN_SCREEN) => self.enter(),
            (CONFIRM, PROMPT | FOR_USER) => self.confirm(from, message.words, &password),
            (LOG_OUT, FOR_USER) => self.log_out(),
            (REMOVE, FOR_USER) => self.remove(name.as_str(), flags),
            _ => Err(Answer::NotAllowed),
        };
        only(answer.err().unwrap_or(Answer::Done))
    }

    fn who_is_here(&self) -> Message {
        let Some(user) = self.user() else {
            return only(Answer::Unknown);
        };
        let mut words = user.words();
        words[3] = self.logins;
        Message {
            label: Answer::Done as u64,
            words,
        }
    }

    /// Has one part of the name and the key.
    fn give_key(&mut self, part: usize) -> Message {
        let (Some(name), Some(key)) = (self.here, &self.key) else {
            return only(Answer::NotAllowed);
        };
        let mut words = [0; 4];
        let parts = key.len() / PART;
        match part {
            0 => words[..2].copy_from_slice(&name.words()),
            _ if part <= parts => {
                let bytes = key[(part - 1) * PART..][..PART].as_chunks().0;
                for (word, bytes) in words.iter_mut().zip(bytes) {
                    *word = u64::from_le_bytes(*bytes);
                }
            }
            _ => return only(Answer::Unknown),
        }
        if part == parts {
            self.key = None;
        }
        Message {
            label: Answer::Done as u64,
            words,
        }
    }

    fn list(&mut self, place: u64) -> Message {
        let mut all = self.accounts.iter().flat_map(|accounts| accounts.all());
        let Some(account) = all.nth(place as usize) else {
            return only(Answer::Unknown);
        };
        let user = account.user();
        let mut flags = 0;
        for (flag, is) in [
            (flags::MANAGES, account.manages),
            (flags::HAS_PASSWORD, account.has_password()),
            (flags::ENCRYPTED, account.is_encrypted()),
            (
                flags::HAS_TPM,
                account.is_encrypted() && self.disk.needs_tpm(&account.name),
            ),
            (flags::IS_HERE, self.here == Some(user.name)),
        ] {
            flags |= if is { flag } else { 0 };
        }
        Listed { user, flags }.message()
    }

    fn check(&mut self, name: Name, password: &Password) -> Result<(), Answer> {
        self.checked = None;
        let key = self.is_user(name, password)?;
        self.checked = Some((name, key));
        Ok(())
    }

    /// The only place that decides whether someone is this user. All who ask share the same
    /// limit, and none of them learns how this knows. Returns the key for the home if that's
    /// encrypted, because there it's the key that knows.
    fn is_user(&mut self, name: Name, password: &Password) -> Result<Option<Box<Key>>, Answer> {
        let accounts = self.accounts.as_ref().ok_or(Answer::Unknown)?;
        let account = accounts.find(name.as_str()).ok_or(Answer::Unknown)?;
        self.may_try(name)?;
        let key = if account.is_encrypted() {
            let key = self.disk.unlock(name.as_str(), &password.0);
            key.map(|key| Some(Box::new(key)))
        } else if account.lets_in(&password.0) {
            Ok(None)
        } else {
            Err(Problem::WrongPassword)
        };
        self.count(name, key)
    }

    fn may_try(&self, name: Name) -> Result<(), Answer> {
        if self.attempts.may_try(name, clock()) {
            return Ok(());
        }
        let _ = LOG.line(format_args!(
            "accounts: {} has to wait, because of too many wrong passwords",
            name.as_str()
        ));
        Err(Answer::TooOften)
    }

    /// If this fails, the counts still hold until the computer restarts.
    fn save_attempts(&mut self) {
        if let Err(why) = self.disk.write_wrong(&self.attempts) {
            let _ = LOG.line(format_args!(
                "accounts: can't save the wrong passwords: {why:?}"
            ));
        }
    }

    fn forget_attempts(&mut self, name: Name) {
        // Most logins have nothing to forget, and then don't wait for the disk.
        if self.attempts.forget(name) {
            self.save_attempts();
        }
    }

    /// Remembers a wrong password for the limit, and says so in the log.
    fn count<T>(&mut self, name: Name, tried: Result<T, Problem>) -> Result<T, Answer> {
        match tried {
            Ok(right) => {
                self.forget_attempts(name);
                Ok(right)
            }
            Err(Problem::WrongPassword) => {
                // On the disk before anyone can see that it was wrong. Otherwise, switching the
                // computer off at that moment would give the try back.
                self.attempts.was_wrong(name, clock());
                self.save_attempts();
                let _ = LOG.line(format_args!(
                    "accounts: wrong password for {}",
                    name.as_str()
                ));
                Err(Answer::WrongPassword)
            }
            Err(Problem::TooOften) => {
                let _ = LOG.line(format_args!(
                    "accounts: the TPM takes no password for a while, because of too many wrong ones"
                ));
                Err(Answer::TooOften)
            }
            Err(Problem::NoKeeper) => {
                let _ = LOG.line(format_args!(
                    "accounts: the TPM has no key for the home of {}",
                    name.as_str()
                ));
                Err(Answer::NeedsRecovery)
            }
            Err(problem) => Err(not_saved("open the home", problem)),
        }
    }

    /// If the user has a password, that is their yes, and any program may have asked for it.
    /// Otherwise, only the prompt knows whether they said so.
    fn confirm(&mut self, from: u64, words: [u64; 4], password: &Password) -> Result<(), Answer> {
        self.confirmed = None;
        let action = Action::from_words(words).ok_or(Answer::BadName)?;
        let name = self.here.ok_or(Answer::NotAllowed)?;
        let accounts = self.accounts.as_ref().ok_or(Answer::Unknown)?;
        let account = accounts.find(name.as_str()).ok_or(Answer::Unknown)?;
        if account.has_password() != (from == FOR_USER) {
            return Err(Answer::NotAllowed);
        }
        self.is_user(name, password)?;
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

    fn manages(&self) -> Result<(), Answer> {
        let accounts = self.accounts.as_ref().ok_or(Answer::NotAllowed)?;
        match accounts.manages(&self.caller()?) {
            true => Ok(()),
            false => Err(Answer::NotAllowed),
        }
    }

    fn changes_programs(&mut self, words: [u64; 4]) -> Result<(), Answer> {
        self.manages()?;
        match Action::from_words(words) {
            Some(action @ Action::Program { .. }) => self.needs_yes(action),
            _ => Err(Answer::BadName),
        }
    }

    fn enter(&mut self) -> Result<(), Answer> {
        if self.here.is_some() {
            return Err(Answer::NotAllowed);
        }
        let (name, key) = self.checked.take().ok_or(Answer::NotAllowed)?;
        self.here = Some(name);
        self.key = key;
        self.untold = true;
        self.logins += 1;
        Ok(())
    }

    fn log_out(&mut self) -> Result<(), Answer> {
        self.here.take().ok_or(Answer::NotAllowed)?;
        self.checked = None;
        self.key = None;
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

    /// Returns the recovery key if there is a new one, and so does `add`.
    fn set_password(&mut self, old: &Password, new: &Password) -> Result<Option<Recovery>, Answer> {
        let who = self.caller()?;
        let accounts = self.accounts.as_ref().ok_or(Answer::NotSaved)?;
        let account = accounts.find(&who).ok_or(Answer::Unknown)?;
        let is_encrypted = account.is_encrypted();
        if is_encrypted && new.0.is_empty() {
            return Err(Answer::NeedsPassword);
        }
        self.is_user(Name::new(&who), old)?;
        if is_encrypted {
            // The list says nothing about this password.
            let changed = self.disk.change_password(&who, &old.0, &new.0);
            return changed.map_err(|problem| not_changed("change the password", problem));
        }
        let hash = hash(new)?;
        // This home was there before anyone chose a password, and stays as it is.
        self.change(|accounts| accounts.set_password(&who, hash))?;
        Ok(None)
    }

    fn add(
        &mut self,
        name: &str,
        password: &Password,
        flags: u64,
    ) -> Result<Option<Recovery>, Answer> {
        let who = self.caller()?;
        let accounts = self.accounts.as_ref().ok_or(Answer::NotSaved)?;
        accounts.may_add(&who, name)?;
        let (is_plain, is_encrypted) = (self.disk.has_home(name), self.disk.has_container(name));
        let has_home = is_plain || is_encrypted;
        if has_home && flags & flags::WITH_HOME == 0 {
            return Err(Answer::HomeExists);
        }
        self.needs_yes(Action::User {
            name: Name::new(name),
            what: ADD,
            flags,
        })?;
        let home = match is_encrypted || !is_plain && !password.0.is_empty() {
            true => Home::Encrypted,
            false => Home::Plain,
        };
        let hash = match home {
            Home::Plain => hash(password)?,
            Home::Encrypted => None,
        };
        let mut recovery = None;
        if is_encrypted {
            // Whoever takes it over must know the password.
            self.may_try(Name::new(name))?;
            let opened = self.disk.unlock(name, &password.0).map(|_key| ());
            self.count(Name::new(name), opened)?;
        } else if !has_home {
            let made = match home {
                Home::Encrypted => self.disk.make_container(name, &password.0),
                Home::Plain => match self.disk.make_home(name) {
                    Ok(()) => Ok(None),
                    Err(_) => Err(Problem::Broken),
                },
            };
            recovery = made.map_err(|problem| not_changed("make a home", problem))?;
        }
        let manages = flags & flags::MANAGES != 0;
        let added = self.change(|accounts| accounts.add(&who, name, manages, home, hash));
        if added.is_err() && !has_home {
            let _ = self.remove_home(name, home);
        }
        if added.is_ok() {
            self.give_pictures();
        }
        added.map(|()| recovery)
    }

    fn remove_home(&mut self, name: &str, home: Home) -> Result<(), Answer> {
        let removed = match home {
            Home::Plain if !self.disk.has_home(name) => Ok(()),
            Home::Plain => self.disk.remove_home(name).map_err(|_| Problem::Broken),
            Home::Encrypted => self.disk.remove_container(name),
        };
        removed.map_err(|problem| {
            not_saved("remove a home", problem);
            Answer::HomeStays
        })
    }

    fn remove(&mut self, name: &str, flags: u64) -> Result<(), Answer> {
        let who = self.caller()?;
        // Nobody gets asked about something that can't work.
        let mut accounts = self.accounts.clone().ok_or(Answer::NotSaved)?;
        let home = accounts.remove(&who, name)?.home;
        let who_goes = Name::new(name);
        let action = Action::User {
            name: who_goes,
            what: REMOVE,
            flags,
        };
        self.needs_yes(action)?;
        self.change(|accounts| accounts.remove(&who, name).map(|_| ()))?;
        self.forget_attempts(who_goes);
        self.disk.remove_picture(name);
        match flags & flags::WITH_HOME {
            0 => Ok(()),
            _ => self.remove_home(name, home),
        }
    }
}

/// The same as `not_saved`, unless it was the TPM that refused.
fn not_changed(what: &str, problem: Problem) -> Answer {
    match (not_saved(what, problem), problem) {
        (_, Problem::TooOften) => Answer::TooOften,
        (answer, _) => answer,
    }
}

/// Logs why something didn't work that has nothing to do with the user.
fn not_saved(what: &str, problem: Problem) -> Answer {
    let _ = LOG.line(format_args!("accounts: can't {what}: {problem:?}"));
    Answer::NotSaved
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
