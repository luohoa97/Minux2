//! The encrypted home of a user: an ext2 file system in a LUKS2 container, which is a file on
//! the disk of the whole system.
//!
//! The container says that it's as large as the disk, but only takes room when something in
//! it needs that. Room that it has once stays its own, also when files in it are removed. So
//! the disk tells how much was in a home at most, and nothing about the files in there: no
//! names, no sizes, no dates, and not how many there are.
//!
//! Linux can open one while Minux isn't running:
//!
//! ```sh
//! sudo cryptsetup open NAME.luks home
//! sudo mount /dev/mapper/home /mnt
//! ```

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

#[cfg(feature = "files")]
pub mod file;
mod filling;
#[cfg(test)]
mod tests;

use alloc::{vec, vec::Vec};
use core::ops::Range;
use ext2::{Block, Broken, Disk, Ext2, Label, Room, Slot};
use luks::{BLOCK, Contents};
pub use luks::{
    CONTENTS, Cost, Failure, Help, KEY, Keeper, Key, Problem, Random, SECRET, Secret, Storage,
    change_password, change_recovery, create as create_header, destroy, has_keeper, unlock,
};

pub use filling::{AT_ONCE as WRITES_AT_ONCE, Filling};

/// Where containers are, each called like its user with [`ENDING`] behind it.
pub const PLACE: &str = "/var/lib/homes";
pub const ENDING: &str = ".luks";

/// How many blocks a new home can have, which is 6 GB like the disk. Older ones have 256 MB until
/// their user logs in.
pub const BLOCKS: u32 = 48 << 15;

/// How large the file must be for that.
pub const SIZE: u64 = size(BLOCKS);

/// How large the file must be for so many blocks.
pub const fn size(blocks: u32) -> u64 {
    CONTENTS + blocks as u64 * BLOCK as u64
}

/// How many files fit in each 128 MB of a new home. Fewer than usual, because the room for them
/// can't stay empty here: it's encrypted zeros. This way it's 13 MB and not 97.
const INODES: u32 = 1024;

/// How many blocks get their room at once.
const PART: u32 = 16;

/// How many blocks to read or write at once. The file service takes no more than that.
const AT_ONCE: u32 = 16;

/// The disk in a container.
pub struct Container<S> {
    storage: S,
    contents: Contents,
    blocks: u32,
    /// Which parts surely have room, one bit for each.
    ready: Vec<u8>,
    /// What it read ahead, already decrypted, and which blocks that are.
    ahead: Vec<u8>,
    ahead_of: Range<u32>,
    /// The last block that someone read.
    last: Option<u32>,
}

impl<S: Storage> Container<S> {
    /// Opens a container in a file of that size. The key must be the right one.
    pub fn open(mut storage: S, size: u64, key: &Key) -> Result<Self, Problem> {
        let contents = luks::open(&mut storage, key)?;
        let blocks = size.saturating_sub(contents.place(0)) / BLOCK as u64;
        let blocks = u32::try_from(blocks).unwrap_or(u32::MAX);
        Ok(Self {
            storage,
            contents,
            blocks,
            ready: vec![0; blocks.div_ceil(PART).div_ceil(8) as usize],
            ahead: Vec::new(),
            ahead_of: 0..0,
            last: None,
        })
    }

    pub fn blocks(&self) -> u32 {
        self.blocks
    }

    fn check(&self, block: u32) -> Result<u64, Broken> {
        match block < self.blocks {
            true => Ok(self.contents.place(block)),
            false => Err(Broken),
        }
    }

    /// Fills those blocks of a part with zeros that have never been written. Encrypted ones
    /// aren't zeros any more, so those that were can be told apart.
    fn fill(&mut self, part: u32) -> Result<(), Failure> {
        let blocks = part * PART..((part + 1) * PART).min(self.blocks);
        // Those zeros don't mean the same any more.
        self.ahead_of = 0..0;
        let place = self.contents.place(blocks.start);
        let mut data = vec![0; blocks.len() * BLOCK];
        self.storage.read(place, &mut data)?;
        let (all, _) = data.as_chunks_mut::<BLOCK>();
        let mut empty: Option<Range<usize>> = None;
        let mut runs = Vec::new();
        for (i, (block, data)) in blocks.zip(all).enumerate() {
            if data.iter().any(|byte| *byte != 0) {
                runs.extend(empty.take());
                continue;
            }
            self.contents.encrypt(block, data);
            empty = Some(empty.map_or(i, |run| run.start)..i + 1);
        }
        runs.extend(empty);
        for run in runs {
            let (start, end) = (run.start * BLOCK, run.end * BLOCK);
            self.storage
                .write(place + start as u64, &data[start..end])?;
        }
        Ok(())
    }

    fn prepare_part(&mut self, part: u32) -> Result<(), Failure> {
        let (byte, bit) = ((part / 8) as usize, 1 << (part % 8));
        if self.ready[byte] & bit == 0 {
            self.fill(part)?;
            self.ready[byte] |= bit;
        }
        Ok(())
    }

    /// Reads this block and those after it at once.
    fn read_ahead(&mut self, block: u32) -> Result<(), Failure> {
        self.ahead_of = 0..0;
        let blocks = block..self.blocks.min(block + AT_ONCE);
        self.ahead.resize(blocks.len() * BLOCK, 0);
        self.storage
            .read(self.contents.place(block), &mut self.ahead)?;
        let (all, _) = self.ahead.as_chunks_mut::<BLOCK>();
        for (block, data) in blocks.clone().zip(all) {
            self.contents.decrypt(block, data);
        }
        self.ahead_of = blocks;
        Ok(())
    }

    /// Writes blocks in a row that are encrypted already.
    fn write_run(&mut self, first: u32, data: &mut Vec<u8>) -> Result<(), Broken> {
        if !data.is_empty() {
            let place = self.contents.place(first);
            self.storage.write(place, data).map_err(|_| Broken)?;
            data.clear();
        }
        Ok(())
    }
}

impl<S: Storage> Disk for Container<S> {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        let place = self.check(block)?;
        let reads_on = self.last.is_some_and(|last| block == last + 1);
        self.last = Some(block);
        // If it can't read them all, it may still work for this one.
        if self.ahead_of.contains(&block) || reads_on && self.read_ahead(block).is_ok() {
            let at = (block - self.ahead_of.start) as usize * BLOCK;
            data.copy_from_slice(&self.ahead[at..][..BLOCK]);
            return Ok(());
        }
        self.storage.read(place, data).map_err(|_| Broken)?;
        self.contents.decrypt(block, data);
        Ok(())
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        let place = self.check(block)?;
        self.ahead_of = 0..0;
        let mut data = *data;
        self.contents.encrypt(block, &mut data);
        self.storage.write(place, &data).map_err(|_| Broken)
    }

    fn write_many(
        &mut self,
        blocks: &mut dyn Iterator<Item = (u32, &Block)>,
    ) -> Result<(), Broken> {
        self.ahead_of = 0..0;
        let mut run = Vec::with_capacity(AT_ONCE as usize * BLOCK);
        let mut first = 0;
        for (block, data) in blocks {
            self.check(block)?;
            let count = (run.len() / BLOCK) as u32;
            if block != first + count || count == AT_ONCE {
                self.write_run(first, &mut run)?;
            }
            if run.is_empty() {
                first = block;
            }
            let mut data = *data;
            self.contents.encrypt(block, &mut data);
            run.extend_from_slice(&data);
        }
        self.write_run(first, &mut run)
    }

    fn flush(&mut self) -> Result<(), Broken> {
        self.storage.flush().map_err(|_| Broken)
    }

    fn prepare(&mut self, block: u32) -> Result<Room, Broken> {
        self.check(block)?;
        match self.prepare_part(block / PART) {
            Ok(()) => Ok(Room::Ready),
            Err(Failure::Full) => Ok(Room::NoneBefore((block / PART + 1) * PART)),
            Err(Failure::Broken) => Err(Broken),
        }
    }
}

/// Makes a new, empty home. The storage must be a new file of [`size`] bytes for so
/// many blocks, all zeros. If this fails, remove it.
pub fn create(
    storage: &mut impl Storage,
    blocks: u32,
    password: &[u8],
    cost: Cost,
    help: Option<Help>,
    time: u32,
    random: Random,
) -> Result<Key, Problem> {
    let key = luks::create(storage, password, cost, help, random)?;
    format(storage, blocks, &key, time, random)?;
    Ok(key)
}

/// Copies the header of a container, with all ways to unlock it, to a new file of zeros. Then
/// [`format`] makes a new home there that has the same key and the same passwords.
pub fn copy_header(from: &mut impl Storage, to: &mut impl Storage) -> Result<(), Problem> {
    const PART: usize = 64 << 10;
    const { assert!(CONTENTS.is_multiple_of(PART as u64)) };
    let mut part = vec![0; PART];
    for at in (0..CONTENTS).step_by(PART) {
        from.read(at, &mut part)?;
        to.write(at, &part)?;
    }
    Ok(to.flush()?)
}

/// Makes an empty home in a container that has only a header. The rest must be zeros.
pub fn format(
    storage: &mut impl Storage,
    blocks: u32,
    key: &Key,
    time: u32,
    random: Random,
) -> Result<(), Problem> {
    let mut disk = Container::open(Borrowed(storage), size(blocks), key)?;
    for tables in ext2::tables(blocks, INODES) {
        for part in tables.start / PART..tables.end.div_ceil(PART) {
            disk.prepare_part(part)?;
        }
    }
    let mut id = [0; 16];
    random(&mut id)?;
    // Marks it as a random UUID.
    id[6] = id[6] & 0x0f | 0x40;
    id[8] = id[8] & 0x3f | 0x80;
    let label = Label {
        name: "home",
        id,
        time,
        inodes: INODES,
    };
    ext2::format(&mut disk, blocks, &label).map_err(|Broken| Problem::Broken)?;
    let mut slots = Vec::new();
    slots
        .try_reserve_exact(SLOTS)
        .map_err(|_| Problem::NoMemory)?;
    slots.resize(SLOTS, Slot::EMPTY);
    let mut files = Ext2::open(disk, blocks, &mut slots).map_err(why)?;
    files.add_journal().map_err(why)?;
    files.settle(0).map_err(why)
}

const SLOTS: usize = 96;
/// With fewer, each new file would wait for the disk.
const SLOTS_TO_FILL: usize = 256;

/// How much a home grows at once.
const STEP: u32 = 1 << 15;

/// Gives a home from an older version of Minux as much room as new ones have, as long as
/// `go_on` says so. It works after every step, and the next login can go on from there.
/// Returns whether it has all of it now.
pub fn grow(
    files: &mut Ext2<impl Disk>,
    blocks: u32,
    mut go_on: impl FnMut() -> bool,
) -> Result<bool, ext2::Problem> {
    while files.blocks() < blocks {
        if !go_on() {
            return Ok(false);
        }
        files.grow((files.blocks() + STEP).min(blocks))?;
    }
    Ok(true)
}

fn why(problem: ext2::Problem) -> Problem {
    match problem {
        ext2::Problem::Full => Problem::Full,
        ext2::Problem::Broken => Problem::Broken,
        _ => Problem::Damaged,
    }
}

impl<S: Storage + ?Sized> Storage for Borrowed<'_, S> {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure> {
        self.0.read(at, to)
    }

    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure> {
        self.0.write(at, from)
    }

    fn flush(&mut self) -> Result<(), Failure> {
        self.0.flush()
    }
}

struct Borrowed<'a, S: ?Sized>(&'a mut S);
