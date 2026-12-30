//! How programs use the 3D commands of the graphics card, through its driver. The card of a
//! virtual machine passes them on to the real one of the computer around it.
//!
//! A program needs a capability for that, which init or the shell hands out. With it, the
//! program gets a connection of its own by [`CONNECT`]. Connections see nothing of each other,
//! and nothing of the screen.
//!
//! The program shares memory with the card, page by page, and gives each page a number. Its
//! [resources](Shape), which are textures and buffers, are in such pages, and so are the
//! commands for the card. The driver never looks at any of it. The memory has to come from the
//! pool, because the driver keeps it until it notices that the program ended.
//!
//! A program can [hand over](HAND_OVER) a resource, as a capability. Whoever has that, such as
//! the compositor, can use the picture without copying it. Then the card keeps the resource
//! until everybody is done with it.
//!
//! What the card should do only starts with a call. The answer has a number, and [`IS_DONE`]
//! says whether the card is done with that.
//!
//! The commands are those of virgl, as Mesa's driver of that name makes them. This has no
//! opinion about them. The computer around this one checks them.
//!
//! When the driver restarts, all connections are gone, and everything that the card knew. The
//! program can connect again.
//!
//! [`Gpu`] does all that.

use crate::{
    Endpoint, Extra, Message, Notification, clock,
    loader::add_tables,
    object::{Source, copy, delete, make, map, unmap},
    pool::{Account, USABLE},
    sleep,
};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use core::num::NonZeroU32;

// A program that didn't come with the system gets a capability to connect from
// [`for_download`]. It can do the same with that, but the card only gives it memory that is
// clean, and not all of it, so that the others have some too.

/// The badge of a capability to connect. Init's own badges are small numbers.
pub const MAY_DRAW: u64 = 1 << 62;

/// Only with [`MAY_DRAW`]. Takes a notification, and returns a connection. The words are the
/// [`Kind`] of the card.
pub const CONNECT: u64 = 1;

/// Only with [`MAY_DRAW`]. Returns a capability that can only [`CONNECT`], for one downloaded
/// program. There is none if the card can't keep it apart from the others.
pub const FOR_DOWNLOAD: u64 = 2;

/// Marks the badge of such a capability, unless one of the marks above it is there too.
pub const DOWNLOAD: u64 = 1 << 60;

// The others are for connections.

/// Shares a frame with the card. The word is the number of the page, below [`MOST_PAGES`].
pub const SHARE: u64 = 2;
/// Takes pages back. The words are the first one, and how many.
pub const TAKE_BACK: u64 = 3;
/// Starts to write what the card can do to memory, from the start of the page in the first
/// word on. That's as long as [`Kind`] says.
pub const DESCRIBE: u64 = 4;
/// Makes a resource. The words are from [`Shape::to_words`], and the last one has the first
/// page in the upper half and how many in the lower one. Returns the number that the card's
/// commands use for it.
pub const MAKE: u64 = 5;
/// Lets the card forget the resource with the number in the first word.
pub const FORGET: u64 = 6;
/// Starts commands. The words are the first page, and how many bytes from there on.
pub const RUN: u64 = 7;
/// Starts to copy a part of a resource from its pages to the card. The words are from
/// [`Part::to_words`].
pub const TO_CARD: u64 = 8;
/// The same in the other direction.
pub const FROM_CARD: u64 = 9;
/// Returns 1 if the card is done with the number in the first word. If not, the notification
/// comes when it's done with anything from this connection. The second word is how
/// often the card refused something.
pub const IS_DONE: u64 = 10;
/// Ends the connection. The driver lets go of the pages soon.
pub const LEAVE: u64 = 11;

/// Makes a capability for the resource with the number in the first word, which must be this
/// connection's own. It only takes [`GIVE`].
pub const HAND_OVER: u64 = 12;
/// Returns a number that nobody can guess, for one [`GIVE`].
pub const EXPECT: u64 = 13;

/// For a capability from [`HAND_OVER`]. Lets the connection that expects the number in the
/// first word use the resource. Returns the resource's number there, and how many bytes it has
/// in its pages. It works until that connection calls [`FORGET`], whatever its owner does.
pub const GIVE: u64 = 1;

/// Marks the badge of a capability from [`HAND_OVER`].
pub const HANDED_OVER: u64 = 1 << 61;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
/// Too much is going on. Try again soon.
pub const BUSY: u64 = 2;
/// There is no card, or it has no 3D commands.
pub const NO_CARD: u64 = 3;

/// How many pages a connection can share.
pub const MOST_PAGES: u64 = 1 << 16;
/// How many pages with commands [`RUN`] takes at once.
pub const MOST_AT_ONCE: u64 = 254;
/// How many pieces a resource can be in, where pages with physical addresses one after
/// another are one piece. Frames from one region mostly are.
pub const MOST_PIECES: usize = 254;
/// How many resources a connection can have.
pub const MOST_RESOURCES: usize = 1 << 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    /// This computer has no card with 3D commands.
    NoCard,
    Busy,
    /// The driver restarted, the program has too much, or it doesn't let this program do that.
    Refused,
    Kernel(Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        Self::Kernel(error)
    }
}

/// Which commands the card takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Kind {
    /// A number of virtio's for the set of what it can do. 2 is virgl's second one.
    pub set: u32,
    pub version: u32,
    /// How many bytes [`DESCRIBE`] writes.
    pub size: u32,
}

/// What a resource is like. All numbers are those of virgl.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    pub target: u8,
    pub format: u16,
    pub bind: u32,
    pub width: u32,
    pub height: u16,
    pub depth: u16,
    pub layers: u16,
    pub last_level: u8,
    pub samples: u8,
    pub flags: u8,
}

impl Shape {
    pub fn to_words(self) -> [u64; 3] {
        let [target, last_level, samples, flags] =
            [self.target, self.last_level, self.samples, self.flags].map(u64::from);
        [
            u64::from(self.width) << 32 | u64::from(self.height) << 16 | u64::from(self.depth),
            u64::from(self.layers) << 48
                | u64::from(self.format) << 32
                | target << 24
                | last_level << 16
                | samples << 8
                | flags,
            u64::from(self.bind),
        ]
    }

    pub fn from_words([size, more, bind]: [u64; 3]) -> Self {
        let byte = |shift: u32| (more >> shift) as u8;
        Self {
            target: byte(24),
            format: (more >> 32) as u16,
            bind: bind as u32,
            width: (size >> 32) as u32,
            height: (size >> 16) as u16,
            depth: size as u16,
            layers: (more >> 48) as u16,
            last_level: byte(16),
            samples: byte(8),
            flags: byte(0),
        }
    }
}

/// A part of a resource, and where it is in the resource's pages.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Part {
    pub resource: u32,
    /// Which of its smaller versions.
    pub level: u8,
    pub x: u32,
    pub y: u16,
    pub z: u16,
    pub width: u32,
    pub height: u16,
    pub depth: u16,
    /// In bytes from the start of its first page.
    pub offset: u32,
    /// From one row or layer to the next, in bytes. With 0, they have no gaps.
    pub stride: u32,
    pub layer_stride: u32,
}

/// The numbers of resources are smaller.
const RESOURCE_BITS: u32 = 24;

impl Part {
    pub fn to_words(self) -> [u64; 4] {
        let pair = |a: u32, b: u32| u64::from(a) << 32 | u64::from(b);
        let sides = [self.y, self.z, self.height, self.depth];
        [
            pair(self.x, self.width),
            sides.into_iter().fold(0, |w, n| w << 16 | u64::from(n)),
            pair(self.stride, self.layer_stride),
            pair(
                self.offset,
                u32::from(self.level) << RESOURCE_BITS | self.resource,
            ),
        ]
    }

    pub fn from_words([row, sides, strides, place]: [u64; 4]) -> Self {
        let side = |shift: u32| (sides >> shift) as u16;
        Self {
            resource: place as u32 & ((1 << RESOURCE_BITS) - 1),
            level: (place as u32 >> RESOURCE_BITS) as u8,
            x: (row >> 32) as u32,
            y: side(48),
            z: side(32),
            width: row as u32,
            height: side(16),
            depth: side(0),
            offset: (place >> 32) as u32,
            stride: (strides >> 32) as u32,
            layer_stride: strides as u32,
        }
    }
}

/// What the pool calls the memory for the card. The C library's own marks are small numbers,
/// or much larger, and the one for the screen is just before.
const MARK: u64 = 1 << 13;

/// How long to wait before asking a busy driver again, in milliseconds.
const SOON: u64 = 1;

/// A program's connection to the card.
pub struct Gpu {
    connection: Endpoint,
    news: Notification,
    kind: Kind,
    space: u64,
    pool: Account,
    start: u64,
    /// How many pages are shared. They have the numbers from 0 on.
    pages: u64,
}

impl Gpu {
    /// Connects with a capability to draw. Page tables come from `memory`. The driver sets
    /// the `bits` of `news`, which must be this program's own, because it's how the driver
    /// finds out that the program ended.
    ///
    /// # Safety
    /// Nothing in this program may use the [`MOST_PAGES`] pages from `start` on, ever.
    pub unsafe fn connect(
        may_draw: Endpoint,
        (news, bits): (Notification, u64),
        space: u64,
        pool: Account,
        start: u64,
    ) -> Result<Self, Failure> {
        let own = copy(news.0, rights::SEND | rights::GRANT, bits)?;
        let result = call(may_draw, CONNECT, [0; 4], Some((own, rights::SEND)));
        delete(own)?;
        let ([set, version, size, _], connection) = result?;
        Ok(Self {
            connection: Endpoint(connection.ok_or(Failure::Refused)?),
            news,
            kind: Kind {
                set: set as u32,
                version: version as u32,
                size: size as u32,
            },
            space,
            pool,
            start,
            pages: 0,
        })
    }

    pub fn kind(&self) -> Kind {
        self.kind
    }

    fn ask(&self, label: u64, words: [u64; 4]) -> Result<[u64; 4], Failure> {
        call(self.connection, label, words, None).map(|(words, _)| words)
    }

    /// Shares this many more pages of new memory, all zeros. Returns the number of the first
    /// one. If it fails, some may be there already, but nobody uses them.
    pub fn grow(&mut self, memory: impl Source, count: u64) -> Result<u64, Failure> {
        let first = self.pages;
        let end = first.checked_add(count).filter(|end| *end <= MOST_PAGES);
        let end = end.ok_or(Error::OutOfMemory)?;
        while self.pages < end {
            let region = self.pool.take(MARK)?;
            let mut result = Ok(());
            for _ in 0..USABLE.min(end - self.pages) {
                result = self.add_page(memory, region);
                if result.is_err() {
                    break;
                }
            }
            delete(region)?;
            result?;
        }
        Ok(first)
    }

    fn add_page(&mut self, memory: impl Source, region: u64) -> Result<(), Failure> {
        let frame = make(region, kind::FRAME)?;
        let address = self.start + self.pages * FRAME_SIZE;
        // SAFETY: nothing uses that address, as `connect` demands. The card can write there,
        // and `address` says so.
        let map = || unsafe { map(self.space, frame, address, access::READ_WRITE) };
        let mapped = match map() {
            Err(Error::NoPageTable) => add_tables(memory, self.space, address).and_then(|()| map()),
            result => result,
        };
        let result = mapped.map_err(Failure::from).and_then(|()| {
            // The card's address of a frame is only for those who could also write there.
            let send = Some((frame, rights::READ | rights::WRITE));
            let shared = call(self.connection, SHARE, [self.pages, 0, 0, 0], send);
            if shared.is_err() {
                // SAFETY: nobody knows about it yet.
                unsafe { unmap(self.space, address) }?;
            }
            shared.map(|_| self.pages += 1)
        });
        delete(frame)?;
        result
    }

    /// Where a shared page is. The next ones follow. The card can write there while it does
    /// something with them, so make no references to it then.
    pub fn address(&self, page: u64) -> *mut u8 {
        assert!(page < self.pages);
        (self.start + page * FRAME_SIZE) as *mut u8
    }

    /// Starts to write what the card can do to a page and those after it.
    pub fn describe(&self, page: u64) -> Result<u64, Failure> {
        self.ask(DESCRIBE, [page, 0, 0, 0]).map(|words| words[0])
    }

    /// Makes a resource in these pages. Returns its number.
    pub fn make(&self, shape: Shape, first: u64, pages: u64) -> Result<u32, Failure> {
        let [a, b, c] = shape.to_words();
        let words = self.ask(MAKE, [a, b, c, first << 32 | pages])?;
        Ok(words[0] as u32)
    }

    /// Lets the card forget a resource. Its pages are free once [`Self::is_done`] says so
    /// about the number that this returns.
    pub fn forget(&self, resource: u32) -> Result<u64, Failure> {
        let words = self.ask(FORGET, [resource.into(), 0, 0, 0])?;
        Ok(words[0])
    }

    /// Makes a capability for a resource. Whoever has it can use that with [`Self::take`].
    pub fn hand_over(&self, resource: u32) -> Result<u64, Failure> {
        let words = [resource.into(), 0, 0, 0];
        let (_, picture) = call(self.connection, HAND_OVER, words, None)?;
        picture.ok_or(Failure::Refused)
    }

    /// Uses a resource that another program handed over. Returns its number, and how many
    /// bytes it has. [`Self::forget`] ends that.
    pub fn take(&self, picture: Endpoint) -> Result<(u32, u32), Failure> {
        let [ticket, ..] = self.ask(EXPECT, [0; 4])?;
        take(picture, ticket)
    }

    /// Starts commands, which are in shared pages from this one on. Don't change them before
    /// that's done.
    pub fn run(&self, page: u64, bytes: u64) -> Result<u64, Failure> {
        // They must be in memory before the card looks.
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        self.ask(RUN, [page, bytes, 0, 0]).map(|words| words[0])
    }

    pub fn to_card(&self, part: Part) -> Result<u64, Failure> {
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        self.ask(TO_CARD, part.to_words()).map(|words| words[0])
    }

    pub fn from_card(&self, part: Part) -> Result<u64, Failure> {
        self.ask(FROM_CARD, part.to_words()).map(|words| words[0])
    }

    /// Whether the card is done with something that one of the others started.
    pub fn is_done(&self, number: u64) -> Result<bool, Failure> {
        let words = self.ask(IS_DONE, [number, 0, 0, 0])?;
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        Ok(words[0] != 0)
    }

    /// Waits until the card is done with that, for at most so many milliseconds. Returns
    /// whether it is. This takes the bits of the notification, all of them.
    pub fn wait(&self, number: u64, limit: u32) -> Result<bool, Failure> {
        let end = clock() + u64::from(limit);
        while !self.is_done(number)? {
            let left = end.saturating_sub(clock()) as u32;
            let Some(left) = NonZeroU32::new(left) else {
                return Ok(false);
            };
            match self.news.wait_for(left) {
                Ok(_) | Err(Error::TimedOut) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(true)
    }
}

impl Gpu {
    /// Ends the connection, and gives all shared memory back. After that, there can be a new
    /// one at the same addresses.
    ///
    /// # Safety
    /// Nothing may use the shared pages any more.
    pub unsafe fn close(self) -> Result<(), Error> {
        // If the driver restarted, it knows nothing about this.
        let _ = self.ask(LEAVE, [0; 4]);
        delete(self.connection.0)?;
        for page in 0..self.pages {
            // SAFETY: the caller promises that nothing uses it.
            unsafe { unmap(self.space, self.start + page * FRAME_SIZE) }?;
        }
        match self.pool.give_back(MARK) {
            // The pool takes it back once the driver has let go of it.
            Ok(()) | Err(Error::InUse) => Ok(()),
            Err(error) => Err(error),
        }
    }
}

/// Returns a capability to connect that is for one downloaded program.
pub fn for_download(may_draw: Endpoint) -> Result<u64, Failure> {
    let (_, only) = call(may_draw, FOR_DOWNLOAD, [0; 4], None)?;
    only.ok_or(Failure::Refused)
}

/// Lets whoever got `ticket` from [`EXPECT`] use a resource that was handed over.
pub fn take(picture: Endpoint, ticket: u64) -> Result<(u32, u32), Failure> {
    let ([number, bytes, ..], _) = call(picture, GIVE, [ticket, 0, 0, 0], None)?;
    Ok((number as u32, bytes as u32))
}

/// Calls the driver, again and again while it's busy.
fn call(
    endpoint: Endpoint,
    label: u64,
    words: [u64; 4],
    send: Option<(u64, u8)>,
) -> Result<([u64; 4], Option<u64>), Failure> {
    /// Only a card that doesn't answer any more takes that long.
    const TRIES: u32 = 5000;
    let extra = Extra { send, accept: true };
    for _ in 0..TRIES {
        let reply = endpoint.call_with(Message { label, words }, extra)?;
        match reply.message.label {
            OK => return Ok((reply.message.words, reply.capability)),
            BUSY => sleep(SOON),
            NO_CARD => return Err(Failure::NoCard),
            _ => return Err(Failure::Refused),
        }
    }
    Err(Failure::Busy)
}
