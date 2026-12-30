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
    object::{Source, delete, make, map, unmap_pages},
};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use core::{arch::asm, num::NonZeroU32};
pub use files_protocol::*;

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
    /// The permission bits. They say nothing about what anyone may do.
    pub mode: u16,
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
    /// How long each call may take.
    limit: Option<NonZeroU32>,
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
        memory: impl Source,
        address: u64,
    ) -> Result<(Self, Open), Failure> {
        // SAFETY: passed on to the caller.
        unsafe { Self::connect_within(grant, space, memory, address, None) }
    }

    /// The same for programs that can't wait forever. After a call that took longer than
    /// `limit`, the connection is of no use any more.
    ///
    /// # Safety
    /// As for [`Files::connect`], until [`Files::disconnect`].
    pub unsafe fn connect_within(
        grant: Endpoint,
        space: u64,
        memory: impl Source,
        address: u64,
        limit: Option<NonZeroU32>,
    ) -> Result<(Self, Open), Failure> {
        let call = |to: Endpoint, request, extra| match limit {
            Some(limit) => to.call_with_for(request, extra, limit),
            None => to.call_with(request, extra),
        };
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
        let reply = call(grant, request, extra);
        delete(notification)?;
        let reply = reply?;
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
            let reply = call(connection, request, extra)?;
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
            limit,
        };
        Ok((files, Open(open)))
    }

    /// Gives the buffer back. The service closes everything once the memory that the
    /// connection was made with is free.
    pub fn disconnect(self, space: u64) -> Result<(), Error> {
        delete(self.connection.0)?;
        // SAFETY: only `Buffer` uses it, and that ends here.
        unsafe { unmap_pages(space, self.buffer.0, BUFFER_FRAMES) }
    }

    fn call(&mut self, label: u64, words: [u64; 4]) -> Result<[u64; 4], Failure> {
        let message = Message { label, words };
        check(match self.limit {
            Some(limit) => self.connection.call_for(message, limit)?,
            None => self.connection.call(message)?,
        })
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

    /// The same for a grant from a program that nobody trusts. Instead of a grant, it could be
    /// an endpoint of its own that answers anything or nothing, so this doesn't wait long, and
    /// asks the service itself what is open now.
    pub fn adopt_from_anyone(&mut self, grant: Endpoint) -> Result<Open, Failure> {
        const ANSWER_WITHIN: NonZeroU32 = NonZeroU32::new(1000).unwrap();
        self.call(EXPECT, [0; 4])?;
        let request = Message {
            label: ADOPT,
            words: [self.number, 0, 0, 0],
        };
        let _ = grant.call_for(request, ANSWER_WITHIN);
        let [open, ..] = self.call(ADOPTED, [0; 4])?;
        open.checked_sub(1).map(Open).ok_or(Failure::NotAllowed)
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

    /// Gets memory with pages of a file in `/usr` that all programs share. See [`PAGES`].
    /// Returns a new handle for the region, and how many pages there are.
    pub fn pages(&mut self, file: Open, first: u64) -> Result<(u64, u64), Failure> {
        let message = Message {
            label: PAGES,
            words: [file.0, first, 0, 0],
        };
        let extra = Extra {
            send: None,
            accept: true,
        };
        let reply = self.connection.call_with(message, extra)?;
        let [count, ..] = check(reply.message)?;
        // There was no free handle for it.
        Ok((reply.capability.ok_or(Failure::NoSpace)?, count))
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
            mode: (kind >> 16) as u16,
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

    /// The same, but also only if no program has it open.
    pub fn remove_unused_directory(&mut self, at: Open, path: &[u8]) -> Result<(), Failure> {
        let length = self.path(path)?;
        self.call(REMOVE, [at.0, length, node::UNUSED_DIRECTORY, 0])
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

    /// Keeps permission bits, for programs that expect them.
    pub fn set_mode(&mut self, at: Open, path: &[u8], mode: u16) -> Result<(), Failure> {
        let length = self.path(path)?;
        self.call(SET_MODE, [at.0, length, mode.into(), 0])
            .map(|_| ())
    }

    /// Locks or unlocks a part of a file, see [`files_protocol::LOCK`]. Returns what is in the
    /// way, if it didn't work.
    pub fn lock(
        &mut self,
        file: Open,
        part: (u64, u64),
        kind: u64,
    ) -> Result<Option<u64>, Failure> {
        let [stopped, ..] = self.call(LOCK, [file.0, part.0, part.1, kind])?;
        Ok((stopped != 0).then_some(stopped))
    }

    /// How many blocks the disk has, how many are free, how many files there can be, and how
    /// many more. All 0 without a disk.
    pub fn room(&mut self, open: Open) -> Result<[u64; 4], Failure> {
        self.call(ROOM, [open.0, 0, 0, 0])
    }

    /// Waits until everything written so far stays, even without power. Otherwise that
    /// takes up to a second.
    pub fn save(&mut self, open: Open) -> Result<(), Failure> {
        self.call(SAVE, [open.0, 0, 0, 0]).map(|_| ())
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

/// How many file services a program can use at once: the one of the whole system, and the
/// one that has the user's encrypted home.
pub const MAX_SERVICES: usize = 2;

/// The connections of a program that uses several file services, as if there were only one.
/// What is open says which it belongs to.
pub struct Services {
    all: [Option<Files>; MAX_SERVICES],
}

/// The bits of an [`Open`] that say to which service it belongs. The others are far fewer.
const OPEN_SHIFT: u32 = 32;

impl Services {
    /// How much room it needs for buffers.
    pub const ROOM: usize = MAX_SERVICES * BUFFER_SIZE;

    pub const NONE: Self = Self {
        all: [const { None }; MAX_SERVICES],
    };

    /// Opens a grant, and connects first if this is the first one from its service.
    ///
    /// # Safety
    /// As for [`Files::connect`], but about [`Self::ROOM`] bytes. Every call needs the same
    /// address.
    pub unsafe fn open_grant(
        &mut self,
        grant: Endpoint,
        space: u64,
        memory: impl Source,
        address: u64,
    ) -> Result<Open, Failure> {
        for (i, place) in self.all.iter_mut().enumerate() {
            let open = match place {
                Some(files) => match files.adopt(grant) {
                    Err(Failure::Elsewhere) => continue,
                    result => result?,
                },
                None => {
                    let address = address + (i * BUFFER_SIZE) as u64;
                    // SAFETY: the caller guarantees it, and each has its own part. If this
                    // fails, nothing tries again with memory there, since mapping it twice
                    // fails too.
                    let (files, open) = unsafe { Files::connect(grant, space, memory, address) }?;
                    *place = Some(files);
                    open
                }
            };
            return Ok(Open(open.0 | (i as u64) << OPEN_SHIFT));
        }
        Err(Failure::TooManyOpen)
    }

    /// The service that has this open, and what it calls it.
    fn of(&mut self, open: Open) -> Result<(&mut Files, Open), Failure> {
        let service = self.all.get_mut((open.0 >> OPEN_SHIFT) as usize);
        let files = service.and_then(Option::as_mut);
        let files = files.ok_or(Failure::Unreachable)?;
        Ok((files, Open(open.0 & ((1 << OPEN_SHIFT) - 1))))
    }

    /// See [`Files::open`]. The others here are also like those of [`Files`].
    pub fn open(&mut self, at: Open, path: &[u8], flags: u64) -> Result<Open, Failure> {
        let (files, inner) = self.of(at)?;
        let open = files.open(inner, path, flags)?;
        Ok(Open(open.0 | at.0 >> OPEN_SHIFT << OPEN_SHIFT))
    }

    pub fn close(&mut self, open: Open) -> Result<(), Failure> {
        let (files, open) = self.of(open)?;
        files.close(open)
    }

    pub fn read(&mut self, file: Open, offset: u64, to: &mut [u8]) -> Result<usize, Failure> {
        let (files, file) = self.of(file)?;
        files.read(file, offset, to)
    }

    pub fn pages(&mut self, file: Open, first: u64) -> Result<(u64, u64), Failure> {
        let (files, file) = self.of(file)?;
        files.pages(file, first)
    }

    pub fn write(&mut self, file: Open, offset: u64, from: &[u8]) -> Result<(usize, u64), Failure> {
        let (files, file) = self.of(file)?;
        files.write(file, offset, from)
    }

    pub fn status(&mut self, at: Open, path: &[u8]) -> Result<Status, Failure> {
        let (files, at) = self.of(at)?;
        files.status(at, path)
    }

    pub fn list<'a>(
        &mut self,
        directory: Open,
        place: u64,
        space: &'a mut [u8],
    ) -> Result<Entries<'a>, Failure> {
        let (files, directory) = self.of(directory)?;
        files.list(directory, place, space)
    }

    pub fn make_directory(&mut self, at: Open, path: &[u8]) -> Result<(), Failure> {
        let (files, at) = self.of(at)?;
        files.make_directory(at, path)
    }

    pub fn remove_file(&mut self, at: Open, path: &[u8]) -> Result<(), Failure> {
        let (files, at) = self.of(at)?;
        files.remove_file(at, path)
    }

    pub fn remove_directory(&mut self, at: Open, path: &[u8]) -> Result<(), Failure> {
        let (files, at) = self.of(at)?;
        files.remove_directory(at, path)
    }

    pub fn remove_unused_directory(&mut self, at: Open, path: &[u8]) -> Result<(), Failure> {
        let (files, at) = self.of(at)?;
        files.remove_unused_directory(at, path)
    }

    /// From one service to another, this fails with [`Failure::Elsewhere`]. Programs then
    /// copy what they wanted to move.
    pub fn rename(
        &mut self,
        (from, old): (Open, &[u8]),
        (to, new): (Open, &[u8]),
    ) -> Result<(), Failure> {
        if from.0 >> OPEN_SHIFT != to.0 >> OPEN_SHIFT {
            return Err(Failure::Elsewhere);
        }
        let (_, to) = self.of(to)?;
        let (files, from) = self.of(from)?;
        files.rename((from, old), (to, new))
    }

    pub fn resize(&mut self, file: Open, size: u64) -> Result<(), Failure> {
        let (files, file) = self.of(file)?;
        files.resize(file, size)
    }

    pub fn lock(
        &mut self,
        file: Open,
        part: (u64, u64),
        kind: u64,
    ) -> Result<Option<u64>, Failure> {
        let (files, file) = self.of(file)?;
        files.lock(file, part, kind)
    }

    pub fn set_mode(&mut self, at: Open, path: &[u8], mode: u16) -> Result<(), Failure> {
        let (files, at) = self.of(at)?;
        files.set_mode(at, path, mode)
    }

    pub fn room(&mut self, open: Open) -> Result<[u64; 4], Failure> {
        let (files, open) = self.of(open)?;
        files.room(open)
    }

    pub fn save(&mut self, open: Open) -> Result<(), Failure> {
        let (files, open) = self.of(open)?;
        files.save(open)
    }

    pub fn share(&mut self, open: Open, rights: u8) -> Result<Endpoint, Failure> {
        let (files, open) = self.of(open)?;
        files.share(open, rights)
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
/// none if the service refuses, for example because the path doesn't exist. If the grant
/// is to write there, or in a home, missing directories get made first.
pub fn grant(
    root: Endpoint,
    path: &str,
    rights: u8,
    limit: NonZeroU32,
) -> Result<Option<u64>, Error> {
    let mut bytes = [0; MAX_GRANT_PATH];
    let in_home = path
        .strip_prefix(HOMES)
        .and_then(|path| path.strip_prefix('/'));
    let parts = in_home.map_or([path, ""], |rest| ["~", rest]);
    let mut length = 0;
    for part in parts {
        let place = bytes.get_mut(length..length + part.len());
        place
            .ok_or(Error::TooLong)?
            .copy_from_slice(part.as_bytes());
        length += part.len();
    }
    let (words, _) = bytes.as_chunks::<8>();
    let makes = rights & rights::WRITE != 0 || path.starts_with(HOMES) || path.starts_with(STATE);
    let missing = if makes { MAKE } else { 0 };
    let request = Message {
        label: GRANT | u64::from(rights) << 32 | missing,
        words: core::array::from_fn(|i| u64::from_le_bytes(words[i])),
    };
    let extra = Extra {
        send: None,
        accept: true,
    };
    let reply = root.call_with_for(request, extra, limit)?;
    Ok(reply.capability.filter(|_| reply.message.label == OK))
}

/// Where services keep what they know. Like a home, a directory in there gets made for whoever
/// is there first, also if they may only read it.
const STATE: &str = "/var/lib/";

/// Makes sure that everything written so far stays on the disk, with the [`ROOT`]
/// capability. Nobody can change anything afterwards, so it's for the very end. Returns
/// whether it worked.
pub fn sync(root: Endpoint, limit: NonZeroU32) -> Result<bool, Error> {
    let request = Message {
        label: SYNC,
        ..Message::default()
    };
    Ok(root.call_for(request, limit)?.label == OK)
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
/// program may change it meanwhile. Eight bytes at once, because an emulated CPU takes as long
/// for each as for one.
///
/// # Safety
/// Both must be valid for that many bytes, and not overlap.
pub unsafe fn copy(from: *const u8, to: *mut u8, length: usize) {
    // SAFETY: the caller promises that the memory is there. The direction flag is
    // clear, as it always is between instructions of Rust code.
    unsafe {
        asm!(
            "rep movsq",
            "mov ecx, {rest:e}",
            "rep movsb",
            rest = in(reg) length % 8,
            inout("rcx") length / 8 => _,
            inout("rsi") from => _,
            inout("rdi") to => _,
            options(nostack, preserves_flags),
        );
    }
}
