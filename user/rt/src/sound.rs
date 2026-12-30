//! How to play sound. A program needs a capability for that, which init or the shell
//! hands out. It allows to play, and nothing else: there is no way to listen.
//!
//! How loud everything and each program is takes [another capability](MAY_CHANGE), which only
//! the desktop's own control gets. It shows which programs play, but not what. A program makes
//! itself quieter by playing smaller numbers.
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
    sleep, start,
};
use abi::{Error, FRAME_SIZE, access, rights};

/// The badge of a capability to play. Init's own badges are small numbers.
pub const MAY_PLAY: u64 = 1 << 62;
/// The badge of a capability to see and change how loud everything is.
pub const MAY_CHANGE: u64 = 1 << 60;

/// Only with [`MAY_PLAY`]. Takes a notification, and returns a connection. The words are what
/// the program calls itself, see [`words_of`]. Nobody checks that name, it's only for people.
pub const CONNECT: u64 = 1;
/// The others are for connections. This returns the shared frame.
pub const BUFFER: u64 = 2;
/// The word is how many samples there are in the buffer. Returns how many of them the
/// service took, and how many wait now.
pub const PLAY: u64 = 3;
/// Takes back what waits, except for as many samples as the word says. Returns how many
/// that were, and how many wait now.
pub const TAKE_BACK: u64 = 4;
/// The rest is for [`MAY_CHANGE`]. The word is a place: 0 for everything together, and from 1
/// on for programs. Returns the number of what is there, or 0 if the place is empty, then the
/// level, 1 if it's muted, and how often anything changed so far. The number for everything is
/// [`EVERYTHING`], and a program that connects again has another one. It's [`REFUSED`] after the
/// last place, and [`NO_CARD`] while there is nothing to play with.
pub const LOOK: u64 = 5;
/// The word is the number of a program. Returns its name.
pub const NAME: u64 = 6;
/// The words are a number, the level, and 1 to mute it. A program that connects again under the
/// same name gets that too.
pub const CHANGE: u64 = 7;

pub const EVERYTHING: u64 = 1;
/// The level that leaves everything as it is. Half of it sounds half as loud.
pub const FULL: u32 = 1 << 16;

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

/// How long the name of a program can be, in bytes.
pub const NAME_LENGTH: usize = 32;

/// A name for a message. What doesn't fit is missing.
pub fn words_of(name: &str) -> [u64; 4] {
    let end = name.floor_char_boundary(NAME_LENGTH);
    let mut words = [0; 4];
    for (i, byte) in name.as_bytes()[..end].iter().enumerate() {
        words[i / 8] |= u64::from(*byte) << (i % 8 * 8);
    }
    words
}

/// The bytes of such a name, with zeros after it.
pub fn bytes_of(words: [u64; 4]) -> [u8; NAME_LENGTH] {
    let mut bytes = [0; NAME_LENGTH];
    for (part, word) in bytes.chunks_exact_mut(8).zip(words) {
        part.copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

/// What someone started this program as.
fn own_name() -> [u64; 4] {
    let first = start::page().arguments().next();
    let name = first
        .and_then(|name| name.to_str().ok())
        .unwrap_or_default();
    words_of(name.rsplit('/').next().unwrap_or_default())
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
        let ask = |endpoint: Endpoint, label, words, send| {
            let request = Message { label, words };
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
        let connection = ask(may_play, CONNECT, own_name(), Some((news, rights::SEND)));
        delete(news)?;
        let connection = Endpoint(connection?);
        let frame = ask(connection, BUFFER, [0; 4], None)?;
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

/// What [`LOOK`] finds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    /// 0 if nothing is there.
    pub number: u64,
    pub level: u32,
    pub muted: bool,
    /// How often anything changed so far, anywhere.
    pub changes: u64,
}

/// The control of the volume, with a capability for that.
#[derive(Clone, Copy)]
pub struct Control(pub Endpoint);

impl Control {
    fn call(self, label: u64, words: [u64; 4]) -> Result<[u64; 4], Failure> {
        check(self.0.call(Message { label, words })?)
    }

    pub fn look(self, place: u64) -> Result<Place, Failure> {
        let [number, level, muted, changes] = self.call(LOOK, [place, 0, 0, 0])?;
        Ok(Place {
            number,
            level: level as u32,
            muted: muted != 0,
            changes,
        })
    }

    /// The name that a program gave itself, with zeros after it.
    pub fn name(self, number: u64) -> Result<[u8; NAME_LENGTH], Failure> {
        Ok(bytes_of(self.call(NAME, [number, 0, 0, 0])?))
    }

    pub fn change(self, number: u64, level: u32, muted: bool) -> Result<(), Failure> {
        self.call(CHANGE, [number, level.into(), muted.into(), 0])?;
        Ok(())
    }
}
