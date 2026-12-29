//! How to talk to the file service.
//!
//! A program can only reach the files and directories that someone handed it a
//! capability for, which is called a grant here. A grant of a directory covers
//! everything inside, and there is no path that leads out of it. It allows
//! reading, writing or both ([`rights::READ`] and [`rights::WRITE`]), and nothing
//! made from it can allow more.
//!
//! A program calls [`CONNECT`] on one of its grants, and [`FRAME`] for each frame
//! of a buffer that it shares with the service. Paths, names and contents go
//! through there. The connection has its own numbers for what is open, which mean
//! nothing in another. Other grants join the same connection with [`EXPECT`] and
//! [`ADOPT`], and [`SHARE`] makes a grant to hand to another program.
//!
//! Paths are relative to something open. They have at most [`MAX_PATH`] bytes,
//! and `..` only goes back up what the same path went down. A path can be empty,
//! which means the open file or directory itself.
//!
//! A file that is removed stays around until nobody has it open. When a program
//! ends, the service notices, and closes everything it had.

use crate::{
    Endpoint, Extra, Message,
    loader::add_tables,
    object::{delete, make, map},
};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use core::{arch::asm, num::NonZeroU32};

/// On a grant: starts a connection. A notification must come along, only so that
/// the service can tell when the program is gone. It may be notified at any time.
/// Returns an endpoint for the calls below, and the connection's number and the
/// open grant as words.
pub const CONNECT: u64 = 1;
/// On a grant: opens it in the connection with the number in the first word, if
/// that expects one. Returns the open file. The connection can use the grant from
/// then on, and the caller learns nothing about the connection.
pub const ADOPT: u64 = 2;
/// Only for init, on the capability with the [`ROOT`] badge: makes a grant. The
/// words are an absolute path like `/etc`, with zeros at the end. The rights are
/// in the upper half of the label.
pub const GRANT: u64 = 3;

/// On a connection, like everything from here on: returns one more frame of the
/// buffer, up to [`BUFFER_FRAMES`]. The other calls need all of them.
pub const FRAME: u64 = 16;
/// Lets the next [`ADOPT`] join.
pub const EXPECT: u64 = 17;
/// Words: what is open, the length of the path, and [`flags`]. Returns what is
/// open now.
pub const OPEN: u64 = 18;
/// Words: what to close.
pub const CLOSE: u64 = 19;
/// Words: the open file, where to start, and how many bytes. Returns how many
/// there were, which is less only at the end of the file.
pub const READ: u64 = 20;
/// Words: the open file, where to start or [`END`], and how many bytes. Returns
/// how many it wrote and where they end. Fewer than asked if memory runs out.
pub const WRITE: u64 = 21;
/// Words: what is open and the length of the path. Returns the size, the
/// [`node`] kind with the rights in the second byte, the file's number, and when
/// it last changed.
pub const STATUS: u64 = 22;
/// Words: the open directory, where to go on or 0, and how many bytes there is
/// room for. Returns how many it put in the buffer, each name after an [`entry`].
/// If that's 0, there are no more.
pub const LIST: u64 = 23;
/// Words: what is open and the length of the path.
pub const MAKE_DIRECTORY: u64 = 24;
/// Words: what is open, the length of the path, and the [`node`] kind it must be.
pub const REMOVE: u64 = 25;
/// Words: what is open and the length of the path, twice. The second path follows
/// the first in the buffer. Replaces a file there, or an empty directory.
pub const RENAME: u64 = 26;
/// Words: the open file and its new size. Adds zeros if it grows.
pub const RESIZE: u64 = 27;
/// Words: what is open, and the rights to pass on. Returns a grant.
pub const SHARE: u64 = 28;

/// The badge of the capability that may use [`GRANT`]. Only init has it.
pub const ROOT: u64 = u64::MAX;

/// For [`WRITE`]: wherever the file ends then.
pub const END: u64 = u64::MAX;

pub const BUFFER_FRAMES: u64 = 16;
pub const BUFFER_SIZE: usize = (BUFFER_FRAMES * FRAME_SIZE) as usize;
pub const MAX_PATH: usize = 4096;
/// How long the name of one file can be.
pub const MAX_NAME: usize = 255;
/// How long a path for [`GRANT`] can be.
pub const MAX_GRANT_PATH: usize = 32;

/// For [`OPEN`], as bits. It needs at least one of the first two.
pub mod flags {
    pub const READ: u64 = 1 << 0;
    pub const WRITE: u64 = 1 << 1;
    /// Makes a file if there is none.
    pub const CREATE: u64 = 1 << 2;
    /// With [`CREATE`]: fails if there is one.
    pub const EXCLUSIVE: u64 = 1 << 3;
    /// Empties the file.
    pub const TRUNCATE: u64 = 1 << 4;
    /// Fails if it isn't a directory.
    pub const DIRECTORY: u64 = 1 << 5;
}

const _: () = assert!(flags::READ == rights::READ as u64 && flags::WRITE == rights::WRITE as u64);

/// What something in a directory can be.
pub mod node {
    pub const FILE: u64 = 1;
    pub const DIRECTORY: u64 = 2;
}

/// Before each name that [`LIST`] returns. The next one starts at a multiple of 8.
pub mod entry {
    /// Where to go on after this one, 8 bytes.
    pub const PLACE: usize = 0;
    /// The file's number, 8 bytes.
    pub const NUMBER: usize = 8;
    /// The [`super::node`] kind, 1 byte.
    pub const KIND: usize = 16;
    /// How long the name is, 1 byte.
    pub const LENGTH: usize = 17;
    pub const NAME: usize = 18;

    /// How much room an entry takes.
    pub const fn size(name: usize) -> usize {
        (NAME + name).next_multiple_of(8)
    }
}

/// Why something failed. These are the labels of replies, and 0 means that it
/// worked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Failure {
    NotFound = 1,
    Exists = 2,
    NotDirectory = 3,
    IsDirectory = 4,
    NotEmpty = 5,
    /// A right is missing, or it's a part of the system that never changes.
    NotAllowed = 6,
    /// The service ran out of memory, or of room for more files.
    NoSpace = 7,
    NameTooLong = 8,
    /// Too many open files, or too many connections.
    TooManyOpen = 9,
    /// This includes numbers that aren't open.
    BadArgument = 10,
    /// The service is gone, or something else is wrong with the capability.
    Unreachable = 11,
}

pub const OK: u64 = 0;

impl Failure {
    pub const fn from_label(label: u64) -> Self {
        match label {
            1 => Self::NotFound,
            2 => Self::Exists,
            3 => Self::NotDirectory,
            4 => Self::IsDirectory,
            5 => Self::NotEmpty,
            6 => Self::NotAllowed,
            7 => Self::NoSpace,
            8 => Self::NameTooLong,
            9 => Self::TooManyOpen,
            10 => Self::BadArgument,
            _ => Self::Unreachable,
        }
    }
}

impl From<Error> for Failure {
    fn from(_: Error) -> Self {
        Self::Unreachable
    }
}

/// An open file or directory. Only means something to the connection it's from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub size: u64,
    pub is_directory: bool,
    /// The [`rights`] that this connection has here.
    pub rights: u8,
    /// No other file ever has the same.
    pub number: u64,
    /// In milliseconds since boot, and 0 if nobody changed it since then.
    pub modified: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    pub name: &'a [u8],
    pub is_directory: bool,
    pub number: u64,
    /// Lists what comes after this one, even if it was removed meanwhile.
    pub place: u64,
}

/// A program's connection to the file service.
pub struct Files {
    connection: Endpoint,
    number: u64,
    buffer: Buffer,
}

impl Files {
    /// Connects with one grant, and returns what that opened. `memory` pays for a
    /// notification and some page tables. The grant itself isn't needed any more.
    ///
    /// # Safety
    /// Nothing in this program may use the [`BUFFER_SIZE`] bytes from `address`
    /// on, ever. It must be the start of a page.
    pub unsafe fn connect(
        grant: Endpoint,
        space: u64,
        memory: u64,
        address: u64,
    ) -> Result<(Self, Open), Failure> {
        // Only the handle to this is deleted below. The object stays until the
        // program's memory is freed, which is what the service looks for.
        let notification = make(memory, kind::NOTIFICATION)?;
        let request = Message {
            label: CONNECT,
            ..Message::default()
        };
        let extra = Extra {
            send: Some((notification, rights::SEND)),
            accept: true,
        };
        let reply = grant.call_with(request, extra)?;
        delete(notification)?;
        let [number, open, ..] = check(reply.message)?;
        let connection = Endpoint(reply.capability.ok_or(Failure::Unreachable)?);
        for page in 0..BUFFER_FRAMES {
            let request = Message {
                label: FRAME,
                ..Message::default()
            };
            let extra = Extra {
                send: None,
                accept: true,
            };
            let reply = connection.call_with(request, extra)?;
            check(reply.message)?;
            let frame = reply.capability.ok_or(Failure::Unreachable)?;
            let address = address + page * FRAME_SIZE;
            // SAFETY: the caller promises that the addresses are free, and only
            // `Buffer` uses them.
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
        let files = Self {
            connection,
            number,
            // SAFETY: it was just mapped, and stays.
            buffer: unsafe { Buffer::new(address) },
        };
        Ok((files, Open(open)))
    }

    fn call(&mut self, label: u64, words: [u64; 4]) -> Result<[u64; 4], Failure> {
        check(self.connection.call(Message { label, words })?)
    }

    fn path(&mut self, path: &[u8]) -> Result<u64, Failure> {
        if path.len() > MAX_PATH {
            return Err(Failure::NameTooLong);
        }
        self.buffer.write(0, path);
        Ok(path.len() as u64)
    }

    /// Opens another grant in this connection. The grant isn't needed after that.
    pub fn adopt(&mut self, grant: Endpoint) -> Result<Open, Failure> {
        // Someone else could use up the invitation with a grant of theirs. That
        // one stays open and unused.
        for _ in 0..8 {
            self.call(EXPECT, [0; 4])?;
            let request = Message {
                label: ADOPT,
                words: [self.number, 0, 0, 0],
            };
            match check(grant.call(request)?) {
                Err(Failure::NotAllowed) => {}
                result => return result.map(|[open, ..]| Open(open)),
            }
        }
        Err(Failure::NotAllowed)
    }

    /// Opens a path with [`flags`].
    pub fn open(&mut self, at: Open, path: &[u8], flags: u64) -> Result<Open, Failure> {
        let length = self.path(path)?;
        let [open, ..] = self.call(OPEN, [at.0, length, flags, 0])?;
        Ok(Open(open))
    }

    pub fn close(&mut self, open: Open) -> Result<(), Failure> {
        self.call(CLOSE, [open.0, 0, 0, 0]).map(|_| ())
    }

    /// Fills the buffer with what is in the file from `offset` on. Returns how many
    /// bytes there were, which is less only at the end of the file.
    pub fn read(&mut self, file: Open, offset: u64, to: &mut [u8]) -> Result<usize, Failure> {
        let mut done = 0;
        // Once even if it's empty, to notice files that can't be read.
        loop {
            let part = (to.len() - done).min(BUFFER_SIZE);
            let [count, ..] = self.call(READ, [file.0, offset + done as u64, part as u64, 0])?;
            let count = (count as usize).min(part);
            self.buffer.read(0, &mut to[done..done + count]);
            done += count;
            if count < BUFFER_SIZE || done == to.len() {
                return Ok(done);
            }
        }
    }

    /// Writes at `offset`, or at the end of the file with [`END`]. The file grows
    /// as needed. Returns how many bytes it wrote, which is less only if memory
    /// ran out, and where they end.
    pub fn write(
        &mut self,
        file: Open,
        mut offset: u64,
        from: &[u8],
    ) -> Result<(usize, u64), Failure> {
        let mut done = 0;
        loop {
            let part = (from.len() - done).min(BUFFER_SIZE);
            self.buffer.write(0, &from[done..done + part]);
            let result = self.call(WRITE, [file.0, offset, part as u64, 0]);
            let [count, end, ..] = match result {
                Err(Failure::NoSpace) if done > 0 => return Ok((done, offset)),
                result => result?,
            };
            done += (count as usize).min(part);
            // Goes on behind this, also if others add to the same file.
            offset = end;
            if (count as usize) < part || done == from.len() {
                return Ok((done, end));
            }
        }
    }

    /// Describes what is at a path. With an empty one, that's `at` itself.
    pub fn status(&mut self, at: Open, path: &[u8]) -> Result<Status, Failure> {
        let length = self.path(path)?;
        let [size, kind, number, modified] = self.call(STATUS, [at.0, length, 0, 0])?;
        Ok(Status {
            size,
            is_directory: kind & 0xff == node::DIRECTORY,
            rights: (kind >> 8) as u8,
            number,
            modified,
        })
    }

    /// Lists a part of a directory. Start with place 0, and go on with the place of
    /// the last entry, until there are none. `space` is for the entries, and must
    /// have room for at least one, which is [`entry::size`] of [`MAX_NAME`].
    pub fn list<'a>(
        &mut self,
        directory: Open,
        place: u64,
        space: &'a mut [u8],
    ) -> Result<Entries<'a>, Failure> {
        let room = space.len().min(BUFFER_SIZE);
        let [length, ..] = self.call(LIST, [directory.0, place, room as u64, 0])?;
        let bytes = &mut space[..(length as usize).min(room)];
        self.buffer.read(0, bytes);
        Ok(Entries(bytes))
    }

    pub fn make_directory(&mut self, at: Open, path: &[u8]) -> Result<(), Failure> {
        let length = self.path(path)?;
        self.call(MAKE_DIRECTORY, [at.0, length, 0, 0]).map(|_| ())
    }

    pub fn remove_file(&mut self, at: Open, path: &[u8]) -> Result<(), Failure> {
        let length = self.path(path)?;
        self.call(REMOVE, [at.0, length, node::FILE, 0]).map(|_| ())
    }

    /// Only works if it's empty.
    pub fn remove_directory(&mut self, at: Open, path: &[u8]) -> Result<(), Failure> {
        let length = self.path(path)?;
        self.call(REMOVE, [at.0, length, node::DIRECTORY, 0])
            .map(|_| ())
    }

    /// Moves a file or directory, all at once. Replaces a file there, or an empty
    /// directory.
    pub fn rename(
        &mut self,
        (from, old): (Open, &[u8]),
        (to, new): (Open, &[u8]),
    ) -> Result<(), Failure> {
        let first = self.path(old)?;
        if new.len() > MAX_PATH {
            return Err(Failure::NameTooLong);
        }
        self.buffer.write(old.len(), new);
        self.call(RENAME, [from.0, first, to.0, new.len() as u64])
            .map(|_| ())
    }

    /// Cuts a file off, or adds zeros.
    pub fn resize(&mut self, file: Open, size: u64) -> Result<(), Failure> {
        self.call(RESIZE, [file.0, size, 0, 0]).map(|_| ())
    }

    /// Makes a grant to hand to another program, with at most the rights that this
    /// connection has. Delete it after that.
    pub fn share(&mut self, open: Open, rights: u8) -> Result<Endpoint, Failure> {
        let request = Message {
            label: SHARE,
            words: [open.0, rights.into(), 0, 0],
        };
        let extra = Extra {
            send: None,
            accept: true,
        };
        let reply = self.connection.call_with(request, extra)?;
        check(reply.message)?;
        reply.capability.map(Endpoint).ok_or(Failure::Unreachable)
    }
}

fn check(reply: Message) -> Result<[u64; 4], Failure> {
    match reply.label {
        OK => Ok(reply.words),
        label => Err(Failure::from_label(label)),
    }
}

/// What [`Files::list`] found.
#[derive(Clone)]
pub struct Entries<'a>(&'a [u8]);

impl<'a> Iterator for Entries<'a> {
    type Item = Entry<'a>;

    fn next(&mut self) -> Option<Entry<'a>> {
        let all = self.0;
        let word = |at: usize| Some(u64::from_le_bytes(*all.get(at..)?.first_chunk()?));
        let length = usize::from(*all.get(entry::LENGTH)?);
        let found = Entry {
            name: all.get(entry::NAME..entry::NAME + length)?,
            is_directory: u64::from(all[entry::KIND]) == node::DIRECTORY,
            number: word(entry::NUMBER)?,
            place: word(entry::PLACE)?,
        };
        self.0 = all.get(entry::size(length)..).unwrap_or(&[]);
        Some(found)
    }
}

/// Asks for a grant of an absolute path, with the [`ROOT`] capability. There is
/// none if the service refuses, for example because the path doesn't exist.
pub fn grant(
    root: Endpoint,
    path: &str,
    rights: u8,
    limit: NonZeroU32,
) -> Result<Option<u64>, Error> {
    let mut bytes = [0; MAX_GRANT_PATH];
    let place = bytes.get_mut(..path.len()).ok_or(Error::TooLong)?;
    place.copy_from_slice(path.as_bytes());
    let (words, _) = bytes.as_chunks::<8>();
    let request = Message {
        label: GRANT | u64::from(rights) << 32,
        words: core::array::from_fn(|i| u64::from_le_bytes(words[i])),
    };
    let extra = Extra {
        send: None,
        accept: true,
    };
    let reply = root.call_with_for(request, extra, limit)?;
    Ok(reply.capability.filter(|_| reply.message.label == OK))
}

/// Memory that the service and a program share. The other side can change it at any
/// time, so nothing here makes a reference to it.
pub struct Buffer(u64);

impl Buffer {
    /// # Safety
    /// [`BUFFER_SIZE`] bytes must be mapped there to read and write, for as long as
    /// this is in use. Nothing else in this program may access them.
    pub unsafe fn new(address: u64) -> Self {
        Self(address)
    }

    /// Copies from the buffer. Panics if that's outside of it.
    pub fn read(&self, at: usize, to: &mut [u8]) {
        assert!(at <= BUFFER_SIZE && to.len() <= BUFFER_SIZE - at);
        let from = (self.0 + at as u64) as *const u8;
        // SAFETY: it's inside the buffer.
        unsafe { copy(from, to.as_mut_ptr(), to.len()) };
    }

    /// Copies to the buffer. Panics if that's outside of it.
    pub fn write(&mut self, at: usize, from: &[u8]) {
        assert!(at <= BUFFER_SIZE && from.len() <= BUFFER_SIZE - at);
        let to = (self.0 + at as u64) as *mut u8;
        // SAFETY: as above.
        unsafe { copy(from.as_ptr(), to, from.len()) };
    }
}

/// Copies memory in a way that the compiler knows nothing about, because another
/// program may change it meanwhile.
///
/// # Safety
/// Both must be valid for that many bytes, and not overlap.
unsafe fn copy(from: *const u8, to: *mut u8, length: usize) {
    // SAFETY: the caller promises that the memory is there. The direction flag is
    // clear, as it always is between instructions of Rust code.
    unsafe {
        asm!(
            "rep movsb",
            inout("rcx") length => _,
            inout("rsi") from => _,
            inout("rdi") to => _,
            options(nostack, preserves_flags),
        );
    }
}
