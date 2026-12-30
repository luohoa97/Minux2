//! The numbers that programs and the file service agree on. `rt::files` explains
//! how they fit together, and calls the service.

#![no_std]
#![forbid(unsafe_code)]

use abi::{Error, FRAME_SIZE, rights};

/// On a grant: starts a connection. A notification must come along, only so that
/// the service can tell when the program is gone. It may be notified at any time.
/// Returns an endpoint for the calls below, and the connection's number and the
/// open grant as words.
pub const CONNECT: u64 = 1;
/// On a grant: opens it in the connection with the number in the first word, if
/// that expects one. Returns the open file. The connection can use the grant from
/// then on, and the caller learns nothing about the connection. If that connection is with
/// another file service, this fails with [`Failure::Elsewhere`].
pub const ADOPT: u64 = 2;
/// Only for init, on the capability with the [`ROOT`] badge: makes a grant. The
/// words are an absolute path like `/etc`, with zeros at the end. The rights are
/// in the upper half of the label. With [`MAKE`] too, missing directories get made.
pub const GRANT: u64 = 3;
/// In the label of a [`GRANT`], beside the rights.
pub const MAKE: u64 = 1 << 40;
/// Only for init, too: finishes all changes, so that they stay without power. The
/// service refuses every call from then on.
pub const SYNC: u64 = 4;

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
/// [`node`] kind with the rights in the second byte and the permission bits in the two
/// after that, the file's number, and when it last changed.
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
/// Words: what is open. Returns once all changes so far, from anyone, stay even without
/// power.
pub const SAVE: u64 = 29;
/// Words: what is open, the length of the path, and the permission bits. Those are only
/// kept for programs that expect them. What a program may do never depends on them.
pub const SET_MODE: u64 = 30;
/// Words: the open file, the first byte, the one behind the last, and the kind of [`lock`].
/// Returns 0 if it worked, or the kind that another program has there. Locks end when the
/// program closes the file, even if it has it open twice.
pub const LOCK: u64 = 31;
/// Words: what is open. Returns how many blocks of [`FRAME_SIZE`] the disk has, how many of
/// them are free, how many files there can be, and how many more. All 0 without a disk.
pub const ROOM: u64 = 32;
/// Returns what the last [`ADOPT`] since [`EXPECT`] opened, plus one, or 0 if none did. Whoever
/// got the grant from a program that it doesn't trust needs this: the grant could be an endpoint
/// of that program, which answers what it wants.
pub const ADOPTED: u64 = 33;

/// Words: the open file, and the first page, a multiple of [`SHARED_PAGES`]. Returns a region of
/// memory with that page and those after it, only to read, and how many there are. The first one
/// is 1 frame after the start of the region, as [`abi::MAP_REGION`] counts. All programs that ask
/// get the same memory. So this only works for files in `/usr`, which never change. It can always
/// fail with [`Failure::NoSpace`], and then the caller has to read the file.
pub const PAGES: u64 = 34;
/// How many pages [`PAGES`] returns at once, except at the end of the file.
pub const SHARED_PAGES: u64 = 126;

/// The badge of the capability that may use [`GRANT`]. Only init has it.
pub const ROOT: u64 = u64::MAX;

/// For [`WRITE`]: wherever the file ends then.
pub const END: u64 = u64::MAX;

pub const BUFFER_FRAMES: u64 = 16;
pub const BUFFER_SIZE: usize = (BUFFER_FRAMES * FRAME_SIZE) as usize;
pub const MAX_PATH: usize = 4096;
/// How long the name of one file can be.
pub const MAX_NAME: usize = 255;
/// How long a path for [`GRANT`] can be. There, `~NAME` stands for that home in [`HOMES`],
/// so that directories in there fit.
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
    /// Fails if it isn't a directory. Without this, a directory can only be opened
    /// to read. To write to one means to make, remove and rename what is in it.
    pub const DIRECTORY: u64 = 1 << 5;
    /// Opens the name itself, whether there is a file or not. It can be shared, and whoever
    /// gets it can make a file with that name and open it, but learns nothing about the rest
    /// of the directory. Only goes together with the first two, and needs the right to write.
    /// The name is only good for as long as someone has it open.
    pub const NAME: u64 = 1 << 6;
}

const _: () = assert!(flags::READ == rights::READ as u64 && flags::WRITE == rights::WRITE as u64);

/// For [`SHARE`], beside the rights: whoever gets this home doesn't find what is private in
/// it. Those are hidden files, such as settings and keys, and what programs keep in
/// [`downloads::PLACE`] or kept in [`downloads::OLD`]. Grants that are made from that one have it too.
pub const WITHOUT_PRIVATE: u8 = 1 << 2;

/// Whether something right inside a home is private.
pub fn is_private(name: &[u8]) -> bool {
    name.starts_with(b".") || name == downloads::OLD
}

/// For [`LOCK`]. Locks only stop other locks, never reading or writing itself.
pub mod lock {
    /// Unlocks.
    pub const NONE: u64 = 0;
    /// Several programs can have this one. Needs the right to read.
    pub const READ: u64 = 1;
    /// Nobody else can have any. Needs the right to write.
    pub const WRITE: u64 = 2;
    /// Beside one of the two above: only asks what is in the way.
    pub const ASK: u64 = 4;
}

/// What something in a directory can be.
pub mod node {
    pub const FILE: u64 = 1;
    pub const DIRECTORY: u64 = 2;
    /// Only for [`REMOVE`](super::REMOVE): a directory that is empty and that no program
    /// has open. Those that ended don't count.
    pub const UNUSED_DIRECTORY: u64 = 3;
}

/// The directory with the homes of all users. Each is called like its user.
pub const HOMES: &str = "/var/home";

/// The numbers of connections have that of the service from this bit on. It's 0 for the one
/// that has the files of the system.
pub const SERVICE_SHIFT: u32 = 48;

/// The directories of programs that didn't come with the system. Each has one of its own,
/// in the directory [`PLACE`](downloads::PLACE) of a user, who is one in [`HOMES`].
/// The service limits what is in it, so that none of them can fill the disk.
pub mod downloads {
    /// From the user's home. The first part starts with a dot, so it's private.
    pub const PLACE: [&str; 2] = [".local", "programs"];
    /// Where they were in older versions, right in the home. The service moves them from there
    /// when it starts. That name stays private, for what couldn't move.
    pub const OLD: &[u8] = b"Programs";
    /// After the name of one that an older version made beside the one that counts. The ones
    /// after the first also get a number, as in `-old-2`.
    pub const KEPT: &str = "-old";
    /// How long the end of a name is that says which program it belongs to: a dash, and half of a
    /// SHA-256 hash in small hexadecimal digits. Before that is what people call the program.
    pub const ENDING: usize = 33;

    /// The end of a directory's name that says which program it belongs to, if this is one.
    pub fn ending(name: &[u8]) -> Option<&[u8]> {
        let start = name.len().checked_sub(ENDING).filter(|start| *start > 0)?;
        let ending = &name[start..];
        let is_digit = |byte: &u8| matches!(byte, b'0'..=b'9' | b'a'..=b'f');
        (ending[0] == b'-' && ending[1..].iter().all(is_digit)).then_some(ending)
    }

    /// Whether what is in the directory with this name was saved by the program with this ending,
    /// also if it's only [`KEPT`].
    pub fn is_by(name: &[u8], ending: &[u8]) -> bool {
        let is_number = |rest: &[u8]| {
            let digits = rest.strip_prefix(b"-");
            rest.is_empty() || digits.is_some_and(|all| all.iter().all(u8::is_ascii_digit))
        };
        let mut starts = 1..name.len().saturating_sub(ending.len() - 1);
        starts.any(|start| {
            name[start..].strip_prefix(ending).is_some_and(|rest| {
                let kept = rest.strip_prefix(KEPT.as_bytes());
                rest.is_empty() || kept.is_some_and(is_number)
            })
        })
    }

    /// How many files and directories each can have: a quarter of what fits on a disk.
    pub const MAX_FILES: u32 = 2048;
    /// Which part of the disk each can take: one of this many.
    pub const PART_OF_DISK: u64 = 4;
    /// How many bytes each can have without a disk.
    pub const BYTES_IN_MEMORY: u64 = 4 << 20;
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
    /// The service ran out of memory or the disk is full, or there are too many files.
    NoSpace = 7,
    NameTooLong = 8,
    /// Too many open files, or too many connections.
    TooManyOpen = 9,
    /// This includes numbers that aren't open.
    BadArgument = 10,
    /// The service is gone, or something else is wrong with the capability.
    Unreachable = 11,
    /// The disk doesn't work, or what is on it makes no sense.
    Broken = 12,
    /// Files can't move between the disk and memory, or from one file service to another.
    Elsewhere = 13,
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
            12 => Self::Broken,
            13 => Self::Elsewhere,
            _ => Self::Unreachable,
        }
    }
}

impl From<Error> for Failure {
    fn from(_: Error) -> Self {
        Self::Unreachable
    }
}
