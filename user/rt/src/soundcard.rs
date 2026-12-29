//! How to talk to the driver of a sound card. It only passes sound on to the device,
//! a short [period](PERIOD) at a time. The sound service is the only one that gets to
//! use it.
//!
//! The periods are in frames that the driver shares, two in each. Each belongs to one
//! side at a time.

use crate::{
    Endpoint, Extra, Message, Notification,
    loader::add_tables,
    object::{copy, delete, map},
    sound::Sample,
};
use abi::{Error, FRAME_SIZE, access, rights};

/// Returns 1 if there is a card, or 0.
pub const INFO: u64 = 1;
/// The word is the number of a shared frame, which this returns.
pub const BUFFER: u64 = 2;
/// Takes a notification, for when a period was played.
pub const WATCH: u64 = 3;
/// The word is the number of the period to play after the ones before. Returns a bit
/// for each period that the card still has.
pub const PLAY: u64 = 4;
/// Returns the same bits.
pub const STATE: u64 = 5;
/// Turns the card off until the next [`PLAY`]. It must have no periods.
pub const REST: u64 = 6;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;

/// How many samples the card gets at once, which are 10 milliseconds.
pub const PERIOD: usize = 480;
pub const PERIODS: usize = 8;
/// How much room there is for each, in bytes.
pub const ROOM: usize = 2048;
pub const PERIOD_SIZE: usize = PERIOD * size_of::<Sample>();
const _: () = assert!(PERIOD_SIZE <= ROOM);

pub const FRAMES: u64 = (PERIODS * ROOM) as u64 / FRAME_SIZE;

/// Whether the driver is gone, until init restarts it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

pub struct Card {
    driver: Endpoint,
    /// Where the frames are mapped.
    start: u64,
    /// Bits for the periods that the card has.
    busy: u32,
    next: usize,
}

impl Card {
    /// Returns nothing if there is no card. The driver sends `played` when there is
    /// room for more.
    ///
    /// # Safety
    /// Nothing in this program may use the [`FRAMES`] pages from `start` on, ever.
    pub unsafe fn connect(
        driver: Endpoint,
        space: u64,
        memory: u64,
        start: u64,
        played: Notification,
    ) -> Result<Option<Self>, Error> {
        let ask = |label, word, send: Option<(u64, u8)>| {
            let request = Message {
                label,
                words: [word, 0, 0, 0],
            };
            let accept = send.is_none();
            driver.call_with(request, Extra { send, accept })
        };
        if ask(INFO, 0, None)?.message.words[0] == 0 {
            return Ok(None);
        }
        for i in 0..FRAMES {
            let frame = ask(BUFFER, i, None)?.capability.ok_or(Error::BadHandle)?;
            let address = start + i * FRAME_SIZE;
            // SAFETY: the caller promises that nothing uses it.
            let map = || unsafe { map(space, frame, address, access::READ_WRITE) };
            match map() {
                Err(Error::NoPageTable) => {
                    add_tables(memory, space, address)?;
                    map()?;
                }
                result => result?,
            }
            delete(frame)?;
        }
        // Without a badge, it would set no bits.
        let played = copy(played.0, rights::SEND | rights::GRANT, 1)?;
        ask(WATCH, 0, Some((played, rights::SEND)))?;
        delete(played)?;
        Ok(Some(Self {
            driver,
            start,
            busy: 0,
            next: 0,
        }))
    }

    fn call(&mut self, label: u64, word: u64) -> Result<(), Broken> {
        let request = Message {
            label,
            words: [word, 0, 0, 0],
        };
        match self.driver.call(request) {
            Ok(Message {
                label: OK,
                words: [busy, ..],
            }) => {
                self.busy = busy as u32;
                Ok(())
            }
            _ => Err(Broken),
        }
    }

    /// How many periods the card has.
    pub fn waiting(&mut self) -> Result<usize, Broken> {
        self.call(STATE, 0)?;
        Ok(self.busy.count_ones() as usize)
    }

    /// Plays one more period, unless the card has all of them.
    pub fn play(&mut self, samples: &[Sample; PERIOD]) -> Result<(), Broken> {
        if self.busy & 1 << self.next != 0 {
            return Ok(());
        }
        let place = (self.start + (self.next * ROOM) as u64) as *mut [Sample; PERIOD];
        // SAFETY: it's mapped, there is enough room, and the card doesn't have it.
        unsafe { place.write_volatile(*samples) };
        let number = self.next;
        self.next = (number + 1) % PERIODS;
        self.call(PLAY, number as u64)
    }

    pub fn rest(&mut self) -> Result<(), Broken> {
        self.call(REST, 0)
    }
}
