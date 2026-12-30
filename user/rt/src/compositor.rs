//! How to talk to a compositor. It speaks the real Wayland protocol, but over
//! shared memory and capabilities instead of a Unix socket.
//!
//! A program calls [`CONNECT`], and then [`FRAME`] for each frame of the
//! connection's memory. In there are two [ring buffers](Sender) of messages, one
//! for each direction. After writing to its own, the program calls [`WAKE`]. The
//! compositor uses the notification it got instead, so that it never waits.
//!
//! Where Wayland sends a file descriptor for `wl_shm.create_pool`, the program
//! asks for as many frames as the pool needs before it sends the request. Those that
//! no pool has yet are for the next one. With [`POOL`], a program can say which frames
//! instead, so it can use them again.
//!
//! The other way, the compositor counts what it sent in [`memories_sent`], and the
//! program gets it with [`RECEIVE`]. That's how it sends a keymap. A program that
//! doesn't care leaves it there: keys have their Linux numbers, and modifiers the
//! bits in [`wayland::protocol::modifier`].
//!
//! For what someone copied, Wayland sends the end of a pipe. Here, that's a
//! [stream](STREAM) that the compositor keeps. Easton only has the first four calls.

use abi::FRAME_SIZE;
use core::sync::atomic::{AtomicU32, Ordering};
use wayland::wire::{HEADER, Header, MAX_MESSAGE};

/// Starts a connection. A notification must come along, which tells the program
/// about new events. The reply has an endpoint for all other calls.
pub const CONNECT: u64 = 1;
/// Returns one more frame of shared memory. The first [`RING_FRAMES`] are the
/// connection's own.
pub const FRAME: u64 = 2;
/// Says that there are new requests. The compositor has handled them when it
/// replies.
pub const WAKE: u64 = 3;
/// Reports what someone did with the keyboard or the mouse, for the input driver
/// only. The first word says what, and the next two depend on that.
pub const INPUT: u64 = 4;

/// The next pool has these frames of the connection: the first, and how many. The first
/// frame of all is 0. From then on, new frames only go to pools that this names.
pub const POOL: u64 = 5;
/// Copies what the compositor sent next to these frames, and forgets it. As for
/// [`POOL`], and they must have been asked for. The reply says how large it is, in
/// bytes. With too few frames, such as none, that's all it does.
///
/// Instead of memory, it can be a stream that the program should write to. Then the size
/// is 0, and the second word of the reply is the stream's number, or 0 if nobody reads
/// it any more.
pub const RECEIVE: u64 = 6;

/// Makes a stream that goes with the next requests like a pool, in the same order. Others
/// write to it, and this program reads. The reply has its number, or 0 if this program
/// has too many.
pub const STREAM: u64 = 7;
/// Copies the next bytes of a stream to a frame of the connection. The words are the
/// stream's number and the frame. The reply says how many bytes there were, and whether
/// the stream is over. If there were none, the program is told when that changes.
pub const READ: u64 = 8;
/// The other way, with the number of bytes as the third word. The reply says how many of
/// them there was room for, and whether nobody reads them.
pub const WRITE: u64 = 9;
/// This program is done with the stream of this number.
pub const CLOSE: u64 = 10;

/// Hands over a resource of the graphics card, from [`crate::gpu3d::HAND_OVER`]. It goes with
/// the next requests like a pool, in the same order.
pub const PICTURE: u64 = 11;

/// Asks whether the compositor still uses any of these frames. As for [`POOL`]. Only if the
/// first word of the reply is 0 can they become part of something else. A program can be
/// done with a picture that is still on the screen.
pub const IN_USE: u64 = 12;

pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;

/// For [`INPUT`]: a key by its Linux number, and whether it's down.
pub const KEY: u64 = 0;
/// How far the mouse moved to the right and down, both signed.
pub const MOTION: u64 = 1;
/// A mouse button by its Linux number, and whether it's down.
pub const BUTTON: u64 = 2;
/// Where the mouse is now, from the left and from the top. Each goes from 0 to
/// [`POSITION_END`], which is the other end of the screen.
pub const POSITION: u64 = 3;
/// How many clicks the wheel turned towards the user, signed. That scrolls down.
pub const WHEEL: u64 = 4;

pub const POSITION_END: u64 = 1 << 16;

/// One frame for the positions, one for requests, and four for events.
pub const RING_FRAMES: u64 = 6;

/// Which word of the first frame counts what the compositor sent. The positions of the
/// rings come before it.
const SENT: usize = 4;

const FRAME_WORDS: usize = FRAME_SIZE as usize / 4;
const REQUESTS: Place = Place {
    positions: 0,
    start: FRAME_WORDS,
    words: FRAME_WORDS,
};
const EVENTS: Place = Place {
    positions: 2,
    start: 2 * FRAME_WORDS,
    words: 4 * FRAME_WORDS,
};
const _: () = assert!(EVENTS.start + EVENTS.words == RING_FRAMES as usize * FRAME_WORDS);
const _: () = assert!(MAX_MESSAGE <= REQUESTS.words);

/// Where a ring is, in words from the start.
struct Place {
    /// Of the first position. The other one follows.
    positions: usize,
    start: usize,
    /// A power of two, so that positions can overflow.
    words: usize,
}

/// One of the two rings. The positions count words, and never go back.
struct Ring {
    written: &'static AtomicU32,
    read: &'static AtomicU32,
    words: &'static [AtomicU32],
}

/// The other side broke the rules.
#[derive(Debug, PartialEq, Eq)]
pub struct Broken;

/// The end of a ring that writes. It doesn't trust the other end, or anything in
/// the shared memory.
pub struct Sender {
    ring: Ring,
    position: u32,
}

/// The end that reads.
pub struct Receiver {
    ring: Ring,
    position: u32,
}

/// The requests and the events of the connection at an address.
///
/// # Safety
/// [`RING_FRAMES`] must be mapped there, readable and writable, for as long as
/// the rings are in use. This program must not access them in any other way.
unsafe fn rings(address: u64) -> (Ring, Ring) {
    // SAFETY: the caller promises that the memory is there. All of it is only
    // ever accessed as atomics, so others can write to it.
    let all = unsafe {
        core::slice::from_raw_parts(
            address as *const AtomicU32,
            RING_FRAMES as usize * FRAME_WORDS,
        )
    };
    let ring = |place: Place| Ring {
        written: &all[place.positions],
        read: &all[place.positions + 1],
        words: &all[place.start..place.start + place.words],
    };
    (ring(REQUESTS), ring(EVENTS))
}

/// How many times the compositor sent memory on this connection.
///
/// # Safety
/// As for [`program_side`], but both can be in use.
pub unsafe fn memories_sent(address: u64) -> &'static AtomicU32 {
    // SAFETY: the caller promises that it's mapped, and it's only used like this.
    unsafe { &*(address as *const AtomicU32).add(SENT) }
}

/// A program's side of a new connection.
///
/// # Safety
/// [`RING_FRAMES`] must be mapped at the address, readable and writable, for as
/// long as the ends are in use. This program must not access them in any other
/// way.
pub unsafe fn program_side(address: u64) -> (Sender, Receiver) {
    // SAFETY: the caller promises the same.
    let (requests, events) = unsafe { rings(address) };
    (Sender::new(requests), Receiver::new(events))
}

/// The compositor's side of a new connection.
///
/// # Safety
/// As for [`program_side`].
pub unsafe fn compositor_side(address: u64) -> (Receiver, Sender) {
    // SAFETY: the caller promises the same.
    let (requests, events) = unsafe { rings(address) };
    (Receiver::new(requests), Sender::new(events))
}

impl Ring {
    fn word(&self, position: u32) -> &AtomicU32 {
        &self.words[position as usize % self.words.len()]
    }
}

impl Sender {
    fn new(ring: Ring) -> Self {
        Self { ring, position: 0 }
    }

    /// Adds a whole message, and returns whether there was room.
    pub fn send(&mut self, message: &[u32]) -> bool {
        let read = self.ring.read.load(Ordering::Acquire);
        // If the other end lies about this, it only hurts itself.
        let used = self.position.wrapping_sub(read) as usize;
        if used + message.len() > self.ring.words.len() {
            return false;
        }
        for word in message {
            let place = self.ring.word(self.position);
            place.store(*word, Ordering::Relaxed);
            self.position = self.position.wrapping_add(1);
        }
        self.ring.written.store(self.position, Ordering::Release);
        true
    }
}

impl Receiver {
    fn new(ring: Ring) -> Self {
        Self { ring, position: 0 }
    }

    /// Copies the next message to the buffer and returns it, if there is one.
    pub fn receive<'a>(
        &mut self,
        buffer: &'a mut [u32; MAX_MESSAGE],
    ) -> Result<Option<&'a [u32]>, Broken> {
        let written = self.ring.written.load(Ordering::Acquire);
        let waiting = written.wrapping_sub(self.position) as usize;
        if waiting == 0 {
            return Ok(None);
        }
        if waiting < HEADER || waiting > self.ring.words.len() {
            return Err(Broken);
        }
        let mut next = || {
            let word = self.ring.word(self.position).load(Ordering::Relaxed);
            self.position = self.position.wrapping_add(1);
            word
        };
        let header = [next(), next()];
        // Only the copy counts from here on, since the original can change.
        let length = Header::read(header).ok_or(Broken)?.length;
        if length > waiting {
            return Err(Broken);
        }
        buffer[..HEADER].copy_from_slice(&header);
        buffer[HEADER..length].fill_with(next);
        self.ring.read.store(self.position, Ordering::Release);
        Ok(Some(&buffer[..length]))
    }
}
