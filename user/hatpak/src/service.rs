//! The service with the programs for everyone. It installs those that people ask for, those that
//! come with the system by themselves, and newer versions of all of them.
//!
//! See `hatpak_core::everyone` for what the command can ask. While this downloads something,
//! others wait.

use crate::{
    Command, For, Output,
    files::{Result, read_text},
    store::Store,
};
use abi::Error;
use alloc::{format, string::String};
use core::{cell::RefCell, convert::Infallible, num::NonZeroU32};
use hatpak_core::{
    FIRST,
    everyone::{
        DONE, FAILED, INSTALL, MAY, NOT_ALLOWED, NOT_CONFIRMED, PART, REMOVE, TEXT, UNKNOWN, UPDATE,
    },
    first,
};
use minux_libc::internet::use_network;
use rt::{
    Endpoint, Log, Message,
    accounts::{Accounts, Action, Answer, ProgramName},
    clock, reply,
    service::{self, CALLS, EXTRAS},
    shell::{ACCOUNTS, MEMORY, NETWORK, SPACE},
    start::capability,
};

/// What init's service list grants first. It finds the rest by name.
const LOG: Log = Log(EXTRAS);

const MINUTE: u64 = 60_000;
/// When to look for something new, in milliseconds after the last time. First, the desktop gets
/// a moment to start. If something doesn't work, such as the internet, it tries again soon, and
/// then less often.
const START: u64 = 5_000;
const AGAIN: [u64; 3] = [MINUTE, 5 * MINUTE, 30 * MINUTE];
const LATER: u64 = 6 * 60 * MINUTE;

const MAX_FIRST: u64 = 64 << 10;

pub fn serve() -> u64 {
    match run() {
        Ok(never) => match never {},
        Err(error) => {
            let _ = LOG.line(format_args!("hatpaks: can't go on: {error:?}"));
            1
        }
    }
}

fn run() -> core::result::Result<Infallible, Error> {
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(capability(SPACE)?, capability(MEMORY)?, |_| {}) }?;
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }
    let accounts = Accounts(Endpoint(capability(ACCOUNTS)?));
    let store = Store::for_everyone().and_then(|store| store.start().map(|()| store));
    let store = store.map_err(|why| {
        let _ = LOG.line(format_args!("hatpaks: {why}"));
        Error::Disconnected
    })?;
    let mut service = Service {
        command: Command {
            store,
            output: Output::Kept(RefCell::default()),
            everyone: None,
            asks: false,
        },
        accounts,
        own: Store::look_at_own(&crate::home()),
        text: String::new(),
        number: 0,
    };
    service::ready()?;
    let mut next = clock() + START;
    let mut failed = 0;
    loop {
        let left = next.saturating_sub(clock()).clamp(1, u32::MAX.into());
        let left = NonZeroU32::new(left as u32).unwrap_or(NonZeroU32::MIN);
        match CALLS.recv_for(false, left) {
            Ok(request) => {
                let answer = service.answer(request.message);
                // The caller may be gone.
                let _ = reply(answer);
            }
            Err(Error::TimedOut) => {
                let wait = match service.look() {
                    true => LATER,
                    false => AGAIN.get(failed).copied().unwrap_or(LATER),
                };
                failed = if wait == LATER { 0 } else { failed + 1 };
                next = clock() + wait;
            }
            Err(error) => return Err(error),
        }
    }
}

struct Service {
    command: Command,
    accounts: Accounts,
    /// What the user who is logged in has for themselves. This can only read it.
    own: Store,
    /// What the last one who asked should read, and its number.
    text: String,
    number: u64,
}

impl Service {
    /// Does something, and returns whether it worked and what it said.
    fn run(&self, f: impl FnOnce(&Command) -> Result<bool>) -> (bool, String) {
        let worked = f(&self.command).unwrap_or_else(|why| {
            self.command.complain(&why);
            false
        });
        let Output::Kept(kept) = &self.command.output else {
            return (worked, String::new());
        };
        (worked, kept.take())
    }

    /// The same for what nobody waits for.
    fn run_alone(&self, f: impl FnOnce(&Command) -> Result<bool>) -> bool {
        let (worked, text) = self.run(f);
        for line in text.lines() {
            let _ = LOG.line(format_args!("hatpaks: {line}"));
        }
        worked
    }

    /// Gets what comes by itself and isn't there yet, and newer versions. Returns whether all of
    /// it worked.
    fn look(&self) -> bool {
        let text = read_text(FIRST, MAX_FIRST).ok().flatten();
        let mut worked = true;
        for (repository, program) in first(&text.unwrap_or_default()) {
            if self.command.store.had(program) {
                continue;
            }
            // Theirs would start anyway. If they remove it, they don't want this one either.
            match self.own.read(program) {
                Ok(None) => {}
                Ok(Some(_)) => {
                    worked &= self.run_alone(|command| {
                        command.store.remember(program)?;
                        command.say(&format!("the user has {program} already\n"));
                        Ok(true)
                    });
                    continue;
                }
                Err(why) => {
                    let _ = LOG.line(format_args!("hatpaks: {why}"));
                    worked = false;
                    continue;
                }
            }
            worked &= self.run_alone(|command| {
                let installed = command.install_from(repository, program, For::Everyone)?;
                if installed {
                    command.store.remember(program)?;
                }
                Ok(installed)
            });
        }
        self.run_alone(|command| command.update(&[], For::Unsaid)) && worked
    }

    fn answer(&mut self, Message { label, words }: Message) -> Message {
        let only = |label| Message {
            label,
            ..Message::default()
        };
        let (worked, text) = match label as u32 as u64 {
            MAY => {
                return only(match self.accounts.may_change_programs() {
                    Ok(Answer::Done) => DONE,
                    _ => NOT_ALLOWED,
                });
            }
            TEXT => return self.part(words[0], words[1]),
            UPDATE => self.run(|command| command.update(&[], For::Unsaid)),
            kind @ (INSTALL | REMOVE) => {
                let Some(name) = ProgramName::from_words(words) else {
                    return only(UNKNOWN);
                };
                let installs = kind == INSTALL;
                match self.accounts.said_yes(Action::Program { name, installs }) {
                    Ok(Answer::Done) => {}
                    Ok(Answer::NotConfirmed) => return only(NOT_CONFIRMED),
                    _ => return only(NOT_ALLOWED),
                }
                let place = (label >> 32) as usize;
                self.run(|command| match installs {
                    true => {
                        let defaults = command.store.defaults();
                        let remote = defaults.get(place).ok_or("there is no such repository")?;
                        command.install_from(remote.url, name.as_str(), For::Everyone)
                    }
                    false => command.remove(&[name.as_str()], For::Me, Some(false)),
                })
            }
            _ => return only(UNKNOWN),
        };
        self.text = text;
        self.number += 1;
        Message {
            label: if worked { DONE } else { FAILED },
            words: [self.number, self.text.len() as u64, 0, 0],
        }
    }

    fn part(&self, number: u64, start: u64) -> Message {
        let rest = usize::try_from(start).ok();
        let rest = rest.and_then(|start| self.text.as_bytes().get(start..));
        let Some(rest) = rest.filter(|_| number == self.number) else {
            return Message {
                label: UNKNOWN,
                ..Message::default()
            };
        };
        let mut bytes = [0; PART];
        let length = rest.len().min(PART);
        bytes[..length].copy_from_slice(&rest[..length]);
        let words = bytes.as_chunks().0;
        Message {
            label: DONE,
            words: core::array::from_fn(|i| u64::from_le_bytes(words[i])),
        }
    }
}
