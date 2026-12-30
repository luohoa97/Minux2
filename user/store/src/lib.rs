//! Keeps the files of `/usr`, each under a hash of its contents, and checks them when
//! they are read.
//!
//! A version of the system is a [`list`] of files with their hashes. It comes with the
//! kernel, and is trusted like it. The contents are on a disk, which isn't: a block that
//! doesn't match is an error.
//!
//! The hashes are those of Linux's fs-verity with SHA-256 and blocks of 4 KiB, so
//! `fsverity digest` gives the same. Each block of a file has a hash, those fill blocks
//! that have hashes too, and so on, until there is only one. So checking a block takes
//! only a few others.
//!
//! On the disk is an ext2 file system. The contents of a file are in `files/`, and its
//! blocks of hashes in `trees/`, if it has any. In both, the name is the hash, with
//! the first two digits as a directory.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(any(test, feature = "make"))]
extern crate std;

pub mod fill;
pub mod list;
#[cfg(any(test, feature = "make"))]
pub mod make;
#[cfg(test)]
mod tests;

use ext2::{BLOCK, Block, Disk, Ext2, Problem, ROOT};
use sha2::{Digest, Sha256};

pub type Hash = [u8; 32];

/// What a disk with a store is called.
pub const LABEL: &str = "minux-system";

/// What the table of partitions says about the one with the store, and about the one that the
/// bootloader reads.
pub const PARTITION_KIND: u8 = 0x83;
pub const BOOT_KIND: u8 = 0x0c;

/// Where the partition with the store is, from the first block of the disk: its first
/// block, and how many there are. Returns nothing if there is none, because the store can
/// also have a disk to itself.
pub fn find_partition(first: &Block) -> Option<(u32, u32)> {
    find_kind(first, PARTITION_KIND)
}

/// The same for the one with the kernels and the boot menu.
pub fn find_boot_partition(first: &Block) -> Option<(u32, u32)> {
    find_kind(first, BOOT_KIND)
}

fn find_kind(first: &Block, kind: u8) -> Option<(u32, u32)> {
    if first[510..512] != [0x55, 0xaa] {
        return None;
    }
    // An ext2 file system leaves these bytes free, so it could have such a table. It
    // would have to be there on purpose, though.
    let (table, _) = first[446..510].as_chunks::<16>();
    let entry = table.iter().find(|entry| entry[4] == kind)?;
    let (numbers, _) = entry[8..].as_chunks::<4>();
    let [start, count] = [numbers[0], numbers[1]].map(u32::from_le_bytes);
    const SECTORS: u32 = BLOCK as u32 / 512;
    (start != 0 && start.is_multiple_of(SECTORS)).then_some((start / SECTORS, count / SECTORS))
}

const FILES: &[u8] = b"files";
const TREES: &[u8] = b"trees";

/// How many hashes a block has.
const HASHES: u64 = (BLOCK / size_of::<Hash>()) as u64;

/// A file's contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct File {
    pub hash: Hash,
    pub size: u64,
}

impl File {
    /// How many blocks a level has. Level 0 is the contents, and each one after that has
    /// the hashes of the one before.
    fn count(&self, level: u32) -> u64 {
        let contents = self.size.div_ceil(BLOCK as u64);
        (0..level).fold(contents, |count, _| count.div_ceil(HASHES))
    }

    /// The level with only one block.
    fn top(&self) -> u32 {
        let mut levels = 0..;
        let top = levels.find(|level| self.count(*level) <= 1);
        top.expect("each has fewer than the one before")
    }

    /// Where a level starts in the file with the hashes, in blocks.
    fn start(&self, level: u32) -> u64 {
        (1..level).map(|below| self.count(below)).sum()
    }

    /// The hash of a file with this size, from that of its last level.
    fn hash_with(&self, top: &Hash) -> Hash {
        // The format calls this a descriptor. The rest is for things that aren't used.
        let mut about = [0; 256];
        // The version of the format, SHA-256, and the size of a block as a power of two.
        about[..3].copy_from_slice(&[1, 1, BLOCK.ilog2() as u8]);
        about[8..16].copy_from_slice(&self.size.to_le_bytes());
        about[16..48].copy_from_slice(top);
        Sha256::digest(about).into()
    }
}

/// Which block of which file something is.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Place {
    file: Hash,
    level: u32,
    index: u64,
}

/// Room for a block that was checked.
#[derive(Clone, Copy)]
pub struct Slot {
    place: Place,
    /// When it was last used, or 0 if it's empty.
    used: u64,
    data: Block,
}

impl Slot {
    /// All zeros, so that it takes no room in a program file.
    pub const EMPTY: Self = Self {
        place: Place {
            file: [0; 32],
            level: 0,
            index: 0,
        },
        used: 0,
        data: [0; BLOCK],
    };
}

/// Where a file is on the disk.
#[derive(Clone, Copy)]
struct Found {
    file: Hash,
    used: u64,
    contents: u32,
    /// 0 if it needs none.
    tree: u32,
}

pub struct Store<'a, D> {
    disk: Ext2<'a, D>,
    slots: &'a mut [Slot],
    found: [Found; 16],
    uses: u64,
    damaged: Option<Hash>,
}

impl<'a, D: Disk> Store<'a, D> {
    /// The slots must be new, and there must be a few.
    pub fn new(disk: Ext2<'a, D>, slots: &'a mut [Slot]) -> Self {
        assert!(!slots.is_empty());
        let nothing = Found {
            file: [0; 32],
            used: 0,
            contents: 0,
            tree: 0,
        };
        Self {
            disk,
            slots,
            found: [nothing; 16],
            uses: 0,
            damaged: None,
        }
    }

    /// Gives a part of a file to `out`, in order and in parts, with the place of each
    /// from the start of the range. Returns how many bytes there were.
    ///
    /// If this fails, `out` may have some of it already. All of that was right.
    pub fn read(
        &mut self,
        file: &File,
        offset: u64,
        length: usize,
        mut out: impl FnMut(usize, &[u8]),
    ) -> Result<usize, Problem> {
        let length = file.size.saturating_sub(offset).min(length as u64) as usize;
        let mut done = 0;
        while done < length {
            let at = offset + done as u64;
            let start = (at % BLOCK as u64) as usize;
            let end = BLOCK.min(start + (length - done));
            let block = self.block(file, at / BLOCK as u64)?;
            out(done, &block[start..end]);
            done += end - start;
        }
        Ok(length)
    }

    /// Returns a file that was damaged or missing, once.
    pub fn take_damaged(&mut self) -> Option<Hash> {
        self.damaged.take()
    }

    /// Returns a block of a file's contents.
    fn block(&mut self, file: &File, index: u64) -> Result<&Block, Problem> {
        let place = |level: u32| Place {
            file: file.hash,
            level,
            index: index / HASHES.pow(level),
        };
        let slot = match self.cached(place(0)) {
            Some(slot) => slot,
            None => {
                let result = self.check(file, place);
                if let Err(Problem::Damaged) = result {
                    self.damaged = Some(file.hash);
                }
                result?
            }
        };
        Ok(&self.slots[slot].data)
    }

    /// Checks a block and those above it, from the top. `place` says which one that is
    /// on each level.
    fn check(&mut self, file: &File, place: impl Fn(u32) -> Place) -> Result<usize, Problem> {
        let top = file.top();
        // From the level above.
        let mut expected = None;
        for level in (0..=top).rev() {
            let this = place(level);
            let slot = match self.cached(this) {
                Some(slot) => slot,
                None => {
                    let slot = self.load(file, this)?;
                    let hash = Sha256::digest(self.slots[slot].data).into();
                    let is_right = match expected {
                        Some(expected) => hash == expected,
                        None => file.hash_with(&hash) == file.hash,
                    };
                    if !is_right {
                        return Err(Problem::Damaged);
                    }
                    // Only now can others find it.
                    self.slots[slot].place = this;
                    self.use_slot(slot);
                    slot
                }
            };
            if level == 0 {
                return Ok(slot);
            }
            let i = (place(level - 1).index % HASHES) as usize;
            let (hashes, _) = self.slots[slot].data.as_chunks();
            expected = Some(hashes[i]);
        }
        unreachable!("the last level is 0")
    }

    fn use_slot(&mut self, slot: usize) {
        self.uses += 1;
        self.slots[slot].used = self.uses;
    }

    fn cached(&mut self, place: Place) -> Option<usize> {
        let mut slots = self.slots.iter();
        let slot = slots.position(|slot| slot.used != 0 && slot.place == place)?;
        self.use_slot(slot);
        Some(slot)
    }

    /// Reads a block, without checking it, into the slot that wasn't used for longest.
    fn load(&mut self, file: &File, place: Place) -> Result<usize, Problem> {
        let found = self.find(file)?;
        let (inode, index) = match place.level {
            0 => (found.contents, place.index),
            level => (found.tree, file.start(level) + place.index),
        };
        let slots = self.slots.iter().enumerate();
        let oldest = slots.min_by_key(|(_, slot)| slot.used);
        let i = oldest.map_or(0, |(i, _)| i);
        let slot = &mut self.slots[i];
        slot.used = 0;
        // What isn't there counts as zeros, as in fs-verity.
        slot.data.fill(0);
        let copy = |at: usize, from: &[u8]| slot.data[at..at + from.len()].copy_from_slice(from);
        self.disk.read(inode, index * BLOCK as u64, BLOCK, copy)?;
        Ok(i)
    }

    fn find(&mut self, file: &File) -> Result<Found, Problem> {
        self.uses += 1;
        let mut known = self.found.iter_mut();
        if let Some(found) = known.find(|f| f.used != 0 && f.file == file.hash) {
            found.used = self.uses;
            return Ok(*found);
        }
        let found = Found {
            file: file.hash,
            used: self.uses,
            contents: self.look_up(FILES, &file.hash)?,
            tree: match file.top() {
                0 => 0,
                _ => self.look_up(TREES, &file.hash)?,
            },
        };
        let oldest = self.found.iter_mut().min_by_key(|found| found.used);
        *oldest.expect("there are some") = found;
        Ok(found)
    }

    fn look_up(&mut self, kind: &[u8], hash: &Hash) -> Result<u32, Problem> {
        let digits = digits(hash);
        let (directory, name) = digits.split_at(2);
        let mut inode = ROOT;
        for name in [kind, directory, name] {
            inode = self.disk.find(inode, name)?.ok_or(Problem::Damaged)?;
        }
        Ok(inode)
    }
}

/// A hash as text.
pub fn digits(hash: &Hash) -> [u8; 64] {
    core::array::from_fn(|i| {
        let digit = hash[i / 2] >> (4 * (1 - i % 2)) & 15;
        b"0123456789abcdef"[usize::from(digit)]
    })
}
