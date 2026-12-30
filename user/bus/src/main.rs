//! The bus: programs send each other D-Bus messages through it. Who may reach whom is in
//! `core`, and how programs get here in [`rt::bus`].
//!
//! Init introduces the services of a desktop, with the names in its list. The launcher is one
//! of them, and introduces the programs that it starts, with those in their needs files.

#![no_std]
#![no_main]

extern crate alloc;

use abi::{Error, rights};
use alloc::{string::String, vec::Vec};
use bus_core::{Bus, Number, Policy};
use core::num::NonZeroU32;
use rt::{
    Extra, Log, Message, Notification, Received,
    bus::{JOIN, LEAVE, LIMIT, MAX_LIMIT, OK, READ, READY, REFUSED, ROOT, WRITE},
    object::{copy, delete},
    picker::{SHORT, bytes, words},
    reply_with,
    service::{self, CALLS, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 2;
const LOG: Log = Log(EXTRAS + 3);

/// Each takes one of the capabilities that this program can have.
const MAX_CONNECTIONS: usize = 128;
/// How often to look for programs that are gone, in milliseconds.
const CHECK_EVERY: NonZeroU32 = NonZeroU32::new(500).unwrap();

/// Marks the badge of a connection. The rest counts them.
const CONNECTION: u64 = 1 << 63;

struct Connection {
    /// No other ever has the same.
    badge: u64,
    notification: Notification,
    policy: Policy,
    limit: String,
    /// See [`READY`].
    picker: Option<u64>,
    /// There is none before it's ready, or after it broke the rules.
    number: Option<Number>,
    is_ready: bool,
    /// Whether it knows that there is something to read.
    is_told: bool,
}

#[derive(Default)]
struct Service {
    bus: Bus,
    connections: Vec<Connection>,
    count: u64,
}

/// What a call gets back: bytes, or a new handle.
#[derive(Default)]
struct Answer {
    text: ([u8; SHORT], usize),
    connection: Option<u64>,
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => {
            let _ = LOG.line(format_args!("bus: {error:?}"));
            1
        }
    }
}

fn run() -> Result<(), Error> {
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(SPACE, MEMORY, |_| {}) }?;
    let mut service = Service::default();
    service::ready()?;
    loop {
        match CALLS.recv_for(true, CHECK_EVERY) {
            Ok(request) => service.handle(ENDPOINT, &request)?,
            Err(Error::TimedOut) => service.drop_dead(),
            Err(error) => return Err(error),
        }
        service.pass_on_news();
    }
}

impl Service {
    fn handle(&mut self, endpoint: u64, request: &Received) -> Result<(), Error> {
        let Message { label, words: sent } = request.message;
        let text = bytes(sent);
        let length = (label >> 32) as usize;
        let answer = match (label & 0xffff_ffff, request.capability) {
            (JOIN, Some(notification)) => self.join(endpoint, request.badge, notification),
            (label, capability) => {
                if let Some(handle) = capability {
                    delete(handle)?;
                }
                let text = text.get(..length);
                text.and_then(|text| self.answer(request.badge, label, text, sent))
            }
        };
        let label = if answer.is_some() { OK } else { REFUSED };
        let Answer { text, connection } = answer.unwrap_or_default();
        let message = Message {
            label: label | (text.1 as u64) << 32,
            words: words(&text.0),
        };
        let extra = Extra {
            send: connection.map(|handle| (handle, rights::SEND | rights::GRANT)),
            accept: false,
        };
        // The caller may be gone.
        let _ = reply_with(message, extra);
        connection.map_or(Ok(()), delete)
    }

    /// Takes over the notification, also if it fails.
    fn join(&mut self, endpoint: u64, from: u64, notification: u64) -> Option<Answer> {
        self.drop_dead();
        let policy = match from {
            ROOT => Some((Policy::everything(), None)),
            _ => self
                .find(from)
                .map(|connection| (connection.policy.clone(), connection.picker)),
        };
        let badge = CONNECTION | (self.count + 1);
        let connection = policy
            .filter(|_| self.connections.len() < MAX_CONNECTIONS)
            .and_then(|(policy, picker)| {
                let new = copy(endpoint, rights::SEND | rights::GRANT, badge).ok()?;
                Some((policy, picker, new))
            });
        let Some((policy, picker, new)) = connection else {
            let _ = delete(notification);
            return None;
        };
        self.count += 1;
        self.connections.push(Connection {
            badge,
            notification: Notification(notification),
            policy,
            limit: String::new(),
            picker,
            number: None,
            is_ready: false,
            is_told: false,
        });
        Some(Answer {
            connection: Some(new),
            ..Answer::default()
        })
    }

    fn find(&mut self, badge: u64) -> Option<&mut Connection> {
        let mut all = self.connections.iter_mut();
        all.find(|connection| connection.badge == badge)
    }

    fn answer(&mut self, badge: u64, label: u64, text: &[u8], words: [u64; 4]) -> Option<Answer> {
        let mut all = self.connections.iter_mut();
        let connection = all.find(|connection| connection.badge == badge)?;
        let mut answer = Answer::default();
        match label {
            LIMIT if !connection.is_ready && connection.limit.len() < MAX_LIMIT => {
                connection.limit.push_str(str::from_utf8(text).ok()?);
            }
            READY if !connection.is_ready => {
                if words[0] != 0 {
                    let policy = Policy::parse(&connection.limit)?;
                    if !policy.is_within(&connection.policy) {
                        return None;
                    }
                    // Another program could pretend to be one that may ask for files.
                    let is_known = words[1] != 0 && connection.policy.is_unlimited();
                    connection.picker = is_known.then_some(words[1]);
                    connection.policy = policy;
                }
                connection.limit = String::new();
                connection.is_ready = true;
                connection.number = Some(
                    self.bus
                        .connect(connection.policy.clone(), connection.picker),
                );
            }
            WRITE => {
                let number = connection.number?;
                if self.bus.write(number, text).is_err() {
                    self.bus.disconnect(number);
                    connection.number = None;
                    return None;
                }
            }
            READ => {
                let count = self.bus.read(connection.number?, &mut answer.text.0);
                answer.text.1 = count;
                connection.is_told = count > 0;
            }
            LEAVE => {
                let place = self.connections.iter().position(|c| c.badge == badge)?;
                self.remove(place);
            }
            _ => return None,
        }
        Some(answer)
    }

    fn remove(&mut self, place: usize) {
        let connection = self.connections.swap_remove(place);
        let _ = delete(connection.notification.0);
        if let Some(number) = connection.number {
            self.bus.disconnect(number);
        }
    }

    /// Forgets the programs that ended.
    fn drop_dead(&mut self) {
        let mut place = 0;
        while let Some(connection) = self.connections.get(place) {
            match connection.notification.notify() {
                Ok(()) => place += 1,
                Err(_) => self.remove(place),
            }
        }
    }

    fn pass_on_news(&mut self) {
        for connection in &mut self.connections {
            let has_news = |number| self.bus.has_news(number);
            if !connection.is_told && connection.number.is_some_and(has_news) {
                connection.is_told = true;
                // It may be gone, which `drop_dead` finds out.
                let _ = connection.notification.notify();
            }
        }
    }
}
