//! How to talk to the driver of a network card. It only moves packets. What they
//! mean is up to the network service, which is the only one that gets to use it.
//!
//! The packets are in frames that the driver shares, two in each. Some are for
//! packets that arrive, and some for those to send. Each belongs to one side at a
//! time, and the calls below pass it on.

use crate::{
    Endpoint, Extra, Message, Notification,
    loader::add_tables,
    object::{copy, delete, map},
};
use abi::{Error, FRAME_SIZE, access, rights};

/// Returns the card's address in the low 6 bytes, and [`PRESENT`]. That's 0 without a
/// card.
pub const INFO: u64 = 1;
/// The word is the number of a shared frame, which this returns. First come those for
/// packets that arrive.
pub const BUFFER: u64 = 2;
/// Takes a notification, for when packets arrive.
pub const WATCH: u64 = 3;
/// The first word has a bit for each packet that the caller is done with. The second
/// says how many new ones it wants, up to three. Returns those, each as [`arrived`]
/// or 0, and then a bit for each packet that is still on its way out.
pub const RECEIVE: u64 = 4;
/// Words: the number of the packet, and how long it is.
pub const SEND: u64 = 5;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;

pub const PRESENT: u64 = 1 << 48;

/// How many packets there are of each sort.
pub const PACKETS: usize = 32;
/// How much room there is for each.
pub const ROOM: usize = 2048;
/// The largest packet with its Ethernet header, which is what every network allows.
pub const MAX_PACKET: usize = 1514;

const PER_FRAME: usize = FRAME_SIZE as usize / ROOM;
/// How many frames there are for each sort.
pub const FRAMES: u64 = (PACKETS / PER_FRAME) as u64;
pub const BUFFER_SIZE: u64 = 2 * FRAMES * FRAME_SIZE;

/// Only for tests: with argument 1, the driver crashes when it sends a packet that
/// ends like this.
pub const CRASH: &[u8; 16] = b"crash the driver";

/// Describes a packet that arrived.
pub const fn arrived(number: usize, length: usize) -> u64 {
    1 << 32 | (number as u64) << 16 | length as u64
}

/// Reads that.
fn parse(word: u64) -> Option<(usize, usize)> {
    let (number, length) = (word >> 16 & 0xffff, word & 0xffff);
    let is_good = word >> 32 == 1 && number < PACKETS as u64 && length <= ROOM as u64;
    is_good.then_some((number as usize, length as usize))
}

/// Whether the driver is gone. Then so is the network, until init restarts both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

pub struct Card {
    driver: Endpoint,
    /// Where the frames are mapped.
    start: u64,
    pub address: [u8; 6],
    /// Packets that arrived and weren't taken yet.
    waiting: [Option<(usize, usize)>; 3],
    /// Bits for the packets that the driver can have back.
    finished: u32,
    /// Bits for those that are on their way out.
    leaving: u32,
}

impl Card {
    /// Returns nothing if there is no card. The driver sends `arrivals` when packets
    /// come in.
    ///
    /// # Safety
    /// Nothing in this program may use the [`BUFFER_SIZE`] bytes from `start` on, ever.
    pub unsafe fn connect(
        driver: Endpoint,
        space: u64,
        memory: u64,
        start: u64,
        arrivals: Notification,
    ) -> Result<Option<Self>, Error> {
        let ask = |label, word, send: Option<(u64, u8)>| {
            let request = Message {
                label,
                words: [word, 0, 0, 0],
            };
            let accept = send.is_none();
            driver.call_with(request, Extra { send, accept })
        };
        let info = ask(INFO, 0, None)?.message.words[0];
        if info & PRESENT == 0 {
            return Ok(None);
        }
        for i in 0..2 * FRAMES {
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
        let arrivals = copy(arrivals.0, rights::SEND | rights::GRANT, 1)?;
        ask(WATCH, 0, Some((arrivals, rights::SEND)))?;
        delete(arrivals)?;
        let [a, b, c, d, e, f, ..] = info.to_le_bytes();
        Ok(Some(Self {
            driver,
            start,
            address: [a, b, c, d, e, f],
            waiting: [None; 3],
            finished: 0,
            leaving: 0,
        }))
    }

    fn call(&self, label: u64, words: [u64; 4]) -> Result<[u64; 4], Broken> {
        match self.driver.call(Message { label, words }) {
            Ok(Message { label: OK, words }) => Ok(words),
            _ => Err(Broken),
        }
    }

    fn update(&mut self) -> Result<(), Broken> {
        let finished = core::mem::take(&mut self.finished);
        let is_empty = self.waiting == [None; 3];
        let wanted = if is_empty { 3 } else { 0 };
        let [a, b, c, leaving] = self.call(RECEIVE, [finished.into(), wanted, 0, 0])?;
        if is_empty {
            self.waiting = [a, b, c].map(parse);
        }
        self.leaving = leaving as u32;
        Ok(())
    }

    /// Takes the next packet that arrived. Give it to [`Self::read`]. When this
    /// returns nothing, a notification follows once there is more.
    pub fn receive(&mut self) -> Result<Option<Arrived>, Broken> {
        if self.waiting == [None; 3] {
            self.update()?;
        }
        let next = self.waiting.iter_mut().find_map(Option::take);
        Ok(next.map(|(number, length)| Arrived { number, length }))
    }

    /// Lets `f` read a packet, and gives it back to the driver.
    pub fn read<R>(&mut self, packet: Arrived, f: impl FnOnce(&[u8]) -> R) -> R {
        let place = self.start + (packet.number * ROOM) as u64;
        // SAFETY: it's mapped, and long enough. The driver is trusted not to touch it
        // until it gets it back, which can't happen before `f` is done.
        let result = f(unsafe { core::slice::from_raw_parts(place as *const u8, packet.length) });
        self.finished |= 1 << packet.number;
        result
    }

    /// Whether [`Self::send`] has room.
    pub fn can_send(&mut self) -> Result<bool, Broken> {
        if self.leaving == u32::MAX {
            self.update()?;
        }
        Ok(self.leaving != u32::MAX)
    }

    /// Sends a packet of up to [`MAX_PACKET`] bytes that `f` writes. Needs room.
    pub fn send<R>(&mut self, length: usize, f: impl FnOnce(&mut [u8]) -> R) -> Result<R, Broken> {
        assert!(length <= MAX_PACKET && self.leaving != u32::MAX);
        let number = self.leaving.trailing_ones() as usize;
        let place = self.start + ((PACKETS + number) * ROOM) as u64;
        // SAFETY: as in `read`. It's not on its way out, so it's this program's.
        let result = f(unsafe { core::slice::from_raw_parts_mut(place as *mut u8, length) });
        self.leaving |= 1 << number;
        self.call(SEND, [number as u64, length as u64, 0, 0])?;
        Ok(result)
    }
}

/// A packet that arrived.
pub struct Arrived {
    number: usize,
    length: usize,
}
