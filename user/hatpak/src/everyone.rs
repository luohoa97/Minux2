//! The programs for everyone, as the command sees them. It can read what is there, and asks the
//! service to change it.

use crate::{
    files::{Result, exists},
    store::Store,
    web::Fetched,
};
use abi::Error;
use alloc::{format, string::String, vec::Vec};
use confirm::{confirm, first_password};
use hatpak_core::{
    FOR_EVERYONE, PROGRAMS,
    everyone::{
        DONE, FAILED, INSTALL, MAY, NOT_ALLOWED, NOT_CONFIRMED, PART, REMOVE, TEXT, UPDATE,
    },
};
use minux_libc::text::Text;
use rt::{
    Endpoint, Message,
    accounts::{Accounts, Action, ProgramName},
    shell::{ACCOUNTS, HATPAKS},
    start::capability,
};

pub struct Everyone {
    pub store: Store,
    /// Not every system has one.
    service: Option<Endpoint>,
}

fn gone(_: Error) -> String {
    "the service with the programs for everyone doesn't answer".into()
}

impl Everyone {
    pub fn new() -> Self {
        Self {
            store: Store::look_at_everyones(),
            service: capability(HATPAKS).ok().map(Endpoint),
        }
    }

    pub fn names(&self) -> Vec<String> {
        match exists(&format!("{FOR_EVERYONE}/{PROGRAMS}")) {
            true => self.store.names().unwrap_or_default(),
            false => Vec::new(),
        }
    }

    /// Which of the repositories that came with the system this is, if it's one.
    pub fn place(&self, fetched: &Fetched) -> Option<usize> {
        let defaults = self.store.defaults();
        let mut all = defaults.iter();
        all.position(|remote| remote.url == fetched.url && remote.key == fetched.key)
    }

    fn service(&self) -> Result<Endpoint> {
        self.service
            .ok_or_else(|| "this system has no programs for everyone".into())
    }

    /// Whether the user manages this computer.
    pub fn may(&self) -> Result<bool> {
        let request = Message {
            label: MAY,
            ..Message::default()
        };
        self.service.map_or(Ok(false), |service| {
            Ok(service.call(request).map_err(gone)?.label == DONE)
        })
    }

    /// Returns whether it worked, and what the user should read about that. Calls `starts` once
    /// the user said yes.
    pub fn install(
        &self,
        place: usize,
        name: &str,
        problems: Text,
        starts: impl Fn(),
    ) -> Result<(bool, String)> {
        self.change(INSTALL | (place as u64) << 32, name, true, problems, starts)
    }

    pub fn remove(&self, name: &str, problems: Text) -> Result<(bool, String)> {
        self.change(REMOVE, name, false, problems, || {})
    }

    pub fn update(&self) -> Result<(bool, String)> {
        self.ask(UPDATE, [0; 4])?
            .ok_or_else(|| gone(Error::Disconnected))
    }

    fn change(
        &self,
        label: u64,
        name: &str,
        installs: bool,
        problems: Text,
        starts: impl Fn(),
    ) -> Result<(bool, String)> {
        let program = ProgramName::new(name).ok_or("no program can be called that")?;
        if !self.may()? {
            self.service()?;
            return Err(NOT_YOU.into());
        }
        let action = Action::Program {
            name: program,
            installs,
        };
        let accounts = capability(ACCOUNTS).map_err(|_| "this system has no accounts")?;
        let accounts = Accounts(Endpoint(accounts));
        let mine = first_password(accounts, problems)?;
        confirm(accounts, action, mine.as_ref(), problems)?;
        starts();
        // The service is busy until it's done, and only then answers.
        self.ask(label, program.words())?
            .ok_or_else(|| "you didn't allow that, so nothing changed".into())
    }

    /// Nothing if the user has to say yes first.
    fn ask(&self, label: u64, words: [u64; 4]) -> Result<Option<(bool, String)>> {
        let service = self.service()?;
        let answer = service.call(Message { label, words }).map_err(gone)?;
        let worked = match answer.label {
            DONE => true,
            FAILED => false,
            NOT_CONFIRMED => return Ok(None),
            NOT_ALLOWED => return Err(NOT_YOU.into()),
            _ => return Err(gone(Error::Disconnected)),
        };
        let [number, length, ..] = answer.words;
        let mut text = Vec::new();
        while (text.len() as u64) < length {
            let request = Message {
                label: TEXT,
                words: [number, text.len() as u64, 0, 0],
            };
            let part = service.call(request).map_err(gone)?;
            if part.label != DONE {
                // Someone else asked for something, so the text is gone. It worked anyway.
                return Ok(Some((worked, String::new())));
            }
            let left = (length as usize - text.len()).min(PART);
            let bytes = part.words.map(u64::to_le_bytes);
            text.extend(&bytes.as_flattened()[..left]);
        }
        let text = String::from_utf8_lossy(&text).into_owned();
        Ok(Some((worked, text)))
    }
}

const NOT_YOU: &str = "only someone who manages this computer can change the programs for everyone";
