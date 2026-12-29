//! How to play sound. A program needs a capability for that, which init or the shell
//! hands out. It allows to play, and nothing else: there is no way to listen.
//!
//! A program calls [`CONNECT`] on it, and [`BUFFER`] for a frame that it shares with
//! the service. Samples go through there. The service adds the sounds of all programs
//! up. When a program ends, the service still plays what it has from it.
//!
//! [`Sound`] does all that.

use crate::{
    Endpoint, Extra, Message, Notification,
    loader::add_tables,
    object::{Source, copy, delete, map},
    sleep,
};
use abi::{Error, FRAME_SIZE, access, rights};

/// The badge of a capability to play. Init's own badges are small numbers.
pub const MAY_PLAY: u64 = 1 << 62;

/// Only with [`MAY_PLAY`]. Takes a notification, and returns a connection.
pub const CONNECT: u64 = 1;
/// The others are for connections. This returns the shared frame.
pub const BUFFER: u64 = 2;
/// The word is how many samples there are in the buffer. Returns how many of them the
/// service took, and how many wait now.
pub const PLAY: u64 = 3;
/// Takes back what waits, except for as many samples as the word says. Returns how many
/// that were, and how many wait now.
pub const TAKE_BACK: u64 = 4;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
/// Many programs play already.
pub const BUSY: u64 = 2;
pub const NO_CARD: u64 = 3;
/// Nobody knows yet whether there is a card, because its driver is starting. Ask again.
pub const NOT_YET: u64 = 4;

/// The left and the right speaker, at one moment.
pub type Sample = [i16; 2];

/// Samples in a second.
pub const RATE: u32 = 48_000;

/// How many samples fit into the shared frame.
pub const AT_ONCE: usize = FRAME_SIZE as usize / size_of::<Sample>();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// This computer has no sound.
    NoCard,
    Busy,
    /// The service is gone, or doesn't let this program play.
    Refused,
    Kernel(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Kernel(error)
    }
}

fn check(reply: Message) -> Result<[u64; 4], Failure> {
    match reply.label {
        OK => Ok(reply.words),
        NO_CARD => Err(Failure::NoCard),
        BUSY => Err(Failure::Busy),
        _ => Err(Failure::Refused),
    }
}

/// A program's connection to the sound service.
pub struct Sound {
    connection: Endpoint,
    buffer: *mut Sample,
    waiting: usize,
}

impl Sound {
    /// Connects with a capability to play. `memory` pays for some page tables. The
    /// service sets the `bits` of `news` when there is room again after
    /// [`Self::play`] took less than everything. It must be this program's own,
    /// because it's how the service finds out that the program ended.
    ///
    /// # Safety
    /// Nothing in this program may use the page at `address`, ever.
    pub unsafe fn connect(
        may_play: Endpoint,
        (news, bits): (Notification, u64),
        space: u64,
        memory: impl Source,
        address: u64,
    ) -> Result<Self, Failure> {
        let ask = |endpoint: Endpoint, label, send| {
            let request = Message {
                label,
                ..Message::default()
            };
            let extra = Extra { send, accept: true };
            let mut reply = endpoint.call_with(request, extra)?;
            // The service gives up after a while.
            while reply.message.label == NOT_YET {
                sleep(1);
                reply = endpoint.call_with(request, extra)?;
            }
            check(reply.message)?;
            reply.capability.ok_or(Failure::Refused)
        };
        let news = copy(news.0, rights::SEND | rights::GRANT, bits)?;
        let connection = ask(may_play, CONNECT, Some((news, rights::SEND)));
        delete(news)?;
        let connection = Endpoint(connection?);
        let frame = ask(connection, BUFFER, None)?;
        // SAFETY: the caller promises that the address is free.
        let map = || unsafe { map(space, frame, address, access::READ_WRITE) };
        match map() {
            Err(Error::NoPageTable) => {
                add_tables(memory, space, address)?;
                map()?;
            }
            result => result?,
        }
        delete(frame)?;
        Ok(Self {
            connection,
            buffer: address as *mut Sample,
            waiting: 0,
        })
    }

    /// Plays these after the ones before. Never waits, and returns how many of them
    /// the service took.
    pub fn play(&mut self, samples: &[Sample]) -> Result<usize, Failure> {
        let mut taken = 0;
        for part in samples.chunks(AT_ONCE) {
            for (i, sample) in part.iter().enumerate() {
                // SAFETY: it's inside the buffer, and there are no references to that.
                unsafe { self.buffer.add(i).write_volatile(*sample) };
            }
            let count = self.call(PLAY, part.len())?.min(part.len());
            taken += count;
            if count < part.len() {
                break;
            }
        }
        Ok(taken)
    }

    /// Takes back samples that wait, to play others in their place. The next `keep` stay,
    /// because it takes a moment to make new ones. Returns how many it took.
    pub fn take_back(&mut self, keep: usize) -> Result<usize, Failure> {
        self.call(TAKE_BACK, keep)
    }

    fn call(&mut self, label: u64, count: usize) -> Result<usize, Failure> {
        let request = Message {
            label,
            words: [count as u64, 0, 0, 0],
        };
        let [samples, waiting, ..] = check(self.connection.call(request)?)?;
        self.waiting = waiting as usize;
        Ok(samples as usize)
    }

    /// How many samples wait to be played.
    pub fn waiting(&mut self) -> Result<usize, Failure> {
        self.call(PLAY, 0)?;
        Ok(self.waiting)
    }
}
