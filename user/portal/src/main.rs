//! The portal: programs that know nothing about Minux ask it for files over D-Bus, as they
//! ask xdg-desktop-portal on Linux. What it understands is in `core`.
//!
//! It has no files and no windows, and never touches what the user picks. It only tells the
//! [picker](rt::picker) which program asks, and that program where its file is: at a path
//! like `/picked/3/notes.txt`, which means nothing to any other program. There, the program's
//! C library gets the file from the picker. The bus says who asks, so nobody can ask in the
//! name of another program, and one without a line `picker` in its needs can't ask at all.

#![no_std]
#![no_main]

extern crate alloc;

use abi::{Error, kind};
use alloc::{format, string::String, vec::Vec};
use bus_core::wire::{self, Kind, Message};
use core::num::NonZeroU32;
use portal_core::{
    Incoming, NAME, Outcome, What, accepted, call_bus, done, number_in, read, response,
};
use rt::{
    Endpoint, Log, Notification,
    bus::{Connection, Refused},
    object::{delete, make},
    picker::{AND_READ, Failure, Picker, ask_for},
    service::{self, EXTRAS},
    shell::BUS,
    start::capability,
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
const LOG: Log = Log(EXTRAS + 2);
/// Only to ask for others.
const PICKER: Endpoint = Endpoint(EXTRAS + 3);

/// How often to look what the user does while there is a window, in milliseconds.
const LOOK_EVERY: NonZeroU32 = NonZeroU32::new(100).unwrap();
/// How many requests can wait, of all programs and of one.
const MAX_REQUESTS: usize = 64;
const MAX_OF_ONE: usize = 4;
/// The most bytes of a file's name.
const MAX_NAME: usize = 255;

enum State {
    /// The bus gets asked who the program is, with a call that has this number.
    Unknown(u32),
    /// Another window is open.
    Waits(Picker),
    /// The user looks at the window.
    Shown(Picker),
}

struct Request {
    /// The program's name on the bus. No other one ever has the same.
    program: String,
    handle: String,
    what: What,
    state: State,
}

impl Drop for Request {
    fn drop(&mut self) {
        if let State::Waits(picker) | State::Shown(picker) = self.state {
            let _ = delete(picker.0.0);
        }
    }
}

struct Portal {
    bus: Connection,
    /// The number of the last message that this sent.
    serial: u32,
    requests: Vec<Request>,
}

/// Why the portal can't go on.
#[derive(Debug)]
enum Problem {
    #[expect(dead_code, reason = "it's for the log")]
    Kernel(Error),
    /// The bus is gone, or ended the connection.
    Bus,
}

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        Self::Kernel(error)
    }
}

impl From<Refused> for Problem {
    fn from(_: Refused) -> Self {
        Self::Bus
    }
}

impl From<wire::Invalid> for Problem {
    fn from(_: wire::Invalid) -> Self {
        Self::Bus
    }
}

fn main(_: usize) -> u64 {
    let Err(problem) = run();
    let _ = LOG.line(format_args!("portal: {problem:?}"));
    1
}

fn run() -> Result<core::convert::Infallible, Problem> {
    let news = Notification(make(MEMORY, kind::NOTIFICATION)?);
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(SPACE, MEMORY, |_| {}) }?;
    let bus = Connection::new(Endpoint(capability(BUS)?), news, 1)?;
    let mut portal = Portal {
        bus,
        serial: 0,
        requests: Vec::new(),
    };
    portal.bus.write(b"\0AUTH EXTERNAL 30\r\nBEGIN\r\n")?;
    portal.send(call_bus("Hello"))?;
    const DO_NOT_WAIT: u32 = 4;
    let request = call_bus("RequestName").with_strings(&[NAME]);
    portal.send(request.with_number(DO_NOT_WAIT))?;
    service::ready()?;
    let mut incoming = Vec::new();
    // What it says before the first message ends with a line of text.
    let mut is_known = false;
    loop {
        while let (bytes, count @ 1..) = portal.bus.read()? {
            incoming.extend_from_slice(&bytes[..count]);
        }
        if !is_known && let Some(end) = incoming.windows(2).position(|two| two == b"\r\n") {
            incoming.drain(..end + 2);
            is_known = true;
        }
        while is_known && let Some(length) = wire::length(&incoming)? {
            if incoming.len() < length {
                break;
            }
            let rest = incoming.split_off(length);
            let message = Message::read(&incoming)?;
            incoming = rest;
            portal.handle(&message)?;
        }
        portal.look()?;
        let is_asking = |request: &Request| !matches!(request.state, State::Unknown(_));
        let result = match portal.requests.iter().any(is_asking) {
            true => news.wait_for(LOOK_EVERY),
            false => news.wait(),
        };
        match result {
            Ok(_) | Err(Error::TimedOut) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

impl Portal {
    /// Returns the number of the message.
    fn send(&mut self, mut message: Message) -> Result<u32, Problem> {
        self.serial = self.serial.checked_add(1).unwrap_or(1);
        message.serial = self.serial;
        self.bus.write(&message.write())?;
        Ok(self.serial)
    }

    fn handle(&mut self, message: &Message) -> Result<(), Problem> {
        if let Some(serial) = message.reply_to {
            return self.learn(serial, message);
        }
        let Some(program) = message.sender.as_deref() else {
            return Ok(());
        };
        match read(message) {
            Incoming::Ask { handle, what } => {
                self.send(accepted(message, &handle))?;
                let its = self.requests.iter().filter(|r| r.program == program);
                let is_free = its.clone().all(|r| r.handle != handle)
                    && its.count() < MAX_OF_ONE
                    && self.requests.len() < MAX_REQUESTS;
                if !is_free || what == What::Unknown {
                    self.send(response(program, &handle, Outcome::Failed))?;
                    return Ok(());
                }
                let question = call_bus("GetConnectionCredentials").with_strings(&[program]);
                let state = State::Unknown(self.send(question)?);
                self.requests.push(Request {
                    program: program.into(),
                    handle,
                    what,
                    state,
                });
            }
            Incoming::Close { handle } => {
                let is_it = |r: &Request| r.program == program && r.handle == handle;
                if let Some(place) = self.requests.iter().position(is_it) {
                    let request = self.requests.remove(place);
                    if let State::Shown(picker) = request.state {
                        let _ = picker.forget();
                    }
                }
                self.send(done(message))?;
            }
            Incoming::Answer(answer) => {
                self.send(answer)?;
            }
            Incoming::Nothing => {}
        }
        Ok(())
    }

    /// Takes what the bus says about a program.
    fn learn(&mut self, serial: u32, answer: &Message) -> Result<(), Problem> {
        let is_it = |r: &Request| matches!(r.state, State::Unknown(number) if number == serial);
        let Some(place) = self.requests.iter().position(is_it) else {
            // The bus also answers when this takes its name.
            return match answer.kind {
                Kind::Error => Err(Problem::Bus),
                _ => Ok(()),
            };
        };
        match number_in(answer).map(|number| ask_for(PICKER, number)) {
            Some(Ok(picker)) => self.requests[place].state = State::Waits(picker),
            _ => self.end(place, Outcome::Failed)?,
        }
        Ok(())
    }

    fn end(&mut self, place: usize, outcome: Outcome) -> Result<(), Problem> {
        let request = self.requests.remove(place);
        self.send(response(&request.program, &request.handle, outcome))?;
        Ok(())
    }

    /// Opens a window if there is none, and finds out what the user picked.
    fn look(&mut self) -> Result<(), Problem> {
        let mut place = 0;
        while let Some(request) = self.requests.get_mut(place) {
            let path;
            let outcome = match request.state {
                State::Unknown(_) => None,
                State::Waits(picker) => {
                    let result = match &request.what {
                        What::Save(name) => picker.save(name, AND_READ),
                        _ => picker.open(),
                    };
                    match result {
                        Ok(()) => {
                            request.state = State::Shown(picker);
                            None
                        }
                        Err(Failure::Busy) => None,
                        Err(_) => Some(Outcome::Failed),
                    }
                }
                State::Shown(picker) => {
                    match picker.answer_for().and_then(|n| path_of(picker, n)) {
                        Ok(picked) => {
                            path = picked;
                            Some(Outcome::Picked(&path))
                        }
                        Err(Failure::Waiting) => None,
                        Err(Failure::Cancelled) => Some(Outcome::Cancelled),
                        // The program ended, or the picker did.
                        Err(_) => Some(Outcome::Failed),
                    }
                }
            };
            match outcome {
                Some(outcome) => self.end(place, outcome)?,
                None => place += 1,
            }
        }
        Ok(())
    }
}

/// Where the C library of the program finds the file.
fn path_of(picker: Picker, number: u64) -> Result<String, Failure> {
    let mut name = [0; MAX_NAME];
    let length = picker.name_of(number, &mut name)?;
    let name = str::from_utf8(&name[..length]).map_err(|_| Failure::Refused)?;
    Ok(format!("/picked/{number}/{name}"))
}
