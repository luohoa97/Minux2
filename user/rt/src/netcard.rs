//! How the driver of a network card and the network service talk to each other. The
//! driver only moves packets, and the service knows what they mean.
//!
//! The driver is the one that calls. So the service never waits for it, and if it
//! crashes, the service and all programs go on: for them it looks like a network that
//! loses packets for a moment, until init has started the driver again.
//!
//! The packets are in frames of the service, two in each. Some are for packets that
//! arrive, and some for those to send. Each belongs to one side at a time, and
//! [`EXCHANGE`] passes it on. While the driver has them mapped, their memory can't be
//! freed, so the card never writes to memory that is used for something else.

use crate::{
    Notification,
    loader::add_tables,
    object::{delete, make, map},
};
use abi::{Error, FRAME_SIZE, access, kind, rights};

/// These are for [`crate::service::DRIVER`]. The word is the number of a shared frame,
/// which this returns. First come those for packets that arrive.
pub const FRAME: u64 = 1;
/// The driver is ready, and starts without any packets to send. The word has the card's
/// address in the low 6 bytes, and [`PRESENT`]. With that comes a notification, for when
/// there is something to do. The word is 0 without a card.
pub const CONNECT: u64 = 2;
/// First come up to three packets that arrived, each from [`describe`] or 0, and then a
/// bit for each packet that is still on its way out. Returns up to three packets to send,
/// and then a bit for each that can be used for others to arrive.
pub const EXCHANGE: u64 = 3;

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

/// Describes a packet.
pub const fn describe(number: usize, length: usize) -> u64 {
    1 << 32 | (number as u64) << 16 | length as u64
}

/// Reads that: the number and the length.
pub fn parse(word: u64) -> Option<(usize, usize)> {
    let (number, length) = (word >> 16 & 0xffff, word & 0xffff);
    let is_good = word >> 32 == 1 && number < PACKETS as u64 && length <= ROOM as u64;
    is_good.then_some((number as usize, length as usize))
}

/// Packets in order, each at most once.
struct Queue {
    packets: [(usize, usize); PACKETS],
    first: usize,
    count: usize,
}

impl Queue {
    const EMPTY: Self = Self {
        packets: [(0, 0); PACKETS],
        first: 0,
        count: 0,
    };

    fn push(&mut self, packet: (usize, usize)) {
        assert!(self.count < PACKETS);
        self.packets[(self.first + self.count) % PACKETS] = packet;
        self.count += 1;
    }

    fn pop(&mut self) -> Option<(usize, usize)> {
        self.count = self.count.checked_sub(1)?;
        let packet = self.packets[self.first];
        self.first = (self.first + 1) % PACKETS;
        Some(packet)
    }
}

/// What the service has of the card.
pub struct Card {
    /// The shared frames, and where they are mapped.
    frames: [u64; 2 * FRAMES as usize],
    start: u64,
    /// How to wake the driver, while there is one.
    driver: Option<Notification>,
    /// Whether it was woken since it last called.
    was_woken: bool,
    arrived: Queue,
    /// Bits for the packets that this side has, of those that arrive.
    held: u32,
    /// Bits for those of them that the driver can have back.
    finished: u32,
    to_send: Queue,
    /// Bits for the packets to send that aren't free.
    leaving: u32,
}

impl Card {
    /// Makes the frames. There is no driver yet.
    ///
    /// # Safety
    /// Nothing in this program may use the [`BUFFER_SIZE`] bytes from `start` on, ever.
    pub unsafe fn new(space: u64, memory: u64, start: u64) -> Result<Self, Error> {
        let mut frames = [0; 2 * FRAMES as usize];
        // SAFETY: passed on to the caller.
        unsafe { make_shared(space, memory, start, &mut frames) }?;
        Ok(Self {
            frames,
            start,
            driver: None,
            was_woken: false,
            arrived: Queue::EMPTY,
            held: 0,
            finished: 0,
            to_send: Queue::EMPTY,
            leaving: 0,
        })
    }

    /// The frame for [`FRAME`], and the rights to pass on.
    pub fn frame(&self, number: u64) -> Option<(u64, u8)> {
        let frame = self.frames.get(usize::try_from(number).ok()?)?;
        Some((*frame, rights::READ | rights::WRITE))
    }

    /// For [`CONNECT`]. Init has stopped the card since the last driver, so nothing uses
    /// the packets any more. Those that were on their way are lost.
    pub fn connect(&mut self, driver: Option<Notification>) -> Result<(), Error> {
        self.forget_driver()?;
        self.driver = driver;
        Ok(())
    }

    fn forget_driver(&mut self) -> Result<(), Error> {
        self.was_woken = false;
        self.arrived = Queue::EMPTY;
        self.held = 0;
        self.finished = 0;
        self.to_send = Queue::EMPTY;
        self.leaving = 0;
        match self.driver.take() {
            Some(old) => delete(old.0),
            None => Ok(()),
        }
    }

    /// The first half of [`EXCHANGE`]: takes what the driver has.
    pub fn take(&mut self, [a, b, c, leaving]: [u64; 4]) {
        for (number, length) in [a, b, c].into_iter().filter_map(parse) {
            if self.held & 1 << number == 0 {
                self.held |= 1 << number;
                self.arrived.push((number, length));
            }
        }
        // It doesn't know about those that wait here.
        let mut waiting = 0;
        for i in 0..self.to_send.count {
            waiting |= 1 << self.to_send.packets[(self.to_send.first + i) % PACKETS].0;
        }
        self.leaving &= leaving as u32 | waiting;
    }

    /// The second half: what the driver gets.
    pub fn give(&mut self) -> [u64; 4] {
        self.was_woken = false;
        let mut next = || self.to_send.pop().map_or(0, |(n, l)| describe(n, l));
        let packets = [next(), next(), next()];
        let finished = core::mem::take(&mut self.finished);
        self.held &= !finished;
        let [a, b, c] = packets;
        [a, b, c, finished.into()]
    }

    /// Wakes the driver if there is something to do for it. If it's gone, so are the
    /// packets.
    pub fn wake_driver(&mut self) -> Result<(), Error> {
        // If there is no room, it has to say which packets left.
        let is_needed = self.to_send.count > 0 || self.leaving == u32::MAX;
        if let Some(driver) = self.driver
            && is_needed
            && !self.was_woken
        {
            // Init stopped the card before it freed this.
            if driver.notify().is_err() {
                return self.forget_driver();
            }
            self.was_woken = true;
        }
        Ok(())
    }

    /// Takes the next packet that arrived. Give it to [`Self::read`].
    pub fn receive(&mut self) -> Option<Arrived> {
        let (number, length) = self.arrived.pop()?;
        Some(Arrived { number, length })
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
    pub fn can_send(&self) -> bool {
        self.leaving != u32::MAX
    }

    /// Sends a packet of up to [`MAX_PACKET`] bytes that `f` writes. Needs room. Without
    /// a driver, the packet is lost, as on any network.
    pub fn send<R>(&mut self, length: usize, f: impl FnOnce(&mut [u8]) -> R) -> R {
        assert!(length <= MAX_PACKET && self.can_send());
        let number = self.leaving.trailing_ones() as usize;
        let place = self.start + ((PACKETS + number) * ROOM) as u64;
        // SAFETY: as in `read`. It's not on its way out, so it's this program's.
        let result = f(unsafe { core::slice::from_raw_parts_mut(place as *mut u8, length) });
        if self.driver.is_some() {
            self.leaving |= 1 << number;
            self.to_send.push((number, length));
        }
        result
    }
}

/// A packet that arrived.
pub struct Arrived {
    number: usize,
    length: usize,
}

/// Makes frames that a service shares with the driver of its device, and maps them one
/// after the other.
///
/// # Safety
/// Nothing in this program may use those pages from `start` on, ever.
pub(crate) unsafe fn make_shared(
    space: u64,
    memory: u64,
    start: u64,
    frames: &mut [u64],
) -> Result<(), Error> {
    for (i, frame) in (0..).zip(frames) {
        *frame = make(memory, kind::FRAME)?;
        let address = start + i * FRAME_SIZE;
        // SAFETY: the caller promises that nothing uses it.
        let map = || unsafe { map(space, *frame, address, access::READ_WRITE) };
        match map() {
            Err(Error::NoPageTable) => {
                add_tables(memory, space, address)?;
                map()?;
            }
            result => result?,
        }
    }
    Ok(())
}
