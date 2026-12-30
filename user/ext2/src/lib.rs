//! The ext2 file system, which Linux can also read and write. It's written from
//! the public description of the format, for disks with blocks of 4 KiB.
//!
//! With a journal like the one of ext3, changes collect in memory until someone calls
//! [`Ext2::commit`]. If the computer stops at any moment, the disk has all of them or
//! none. See [`journal`].
//!
//! Without one, every change goes to the disk before the call returns, in an order that
//! never leaves anything pointing to something that isn't there. If the computer stops
//! in the middle, some space can stay taken until Linux's `e2fsck` frees it.
//!
//! Nothing here is specific to Minux. The build uses it to make new disks, and its
//! tests run on any computer.

#![no_std]
#![forbid(unsafe_code)]

mod cache;
mod directory;
mod format;
mod journal;
mod space;

pub use cache::Slot;
pub use directory::Entry;
pub use format::{INODES, Label, format, tables};

use cache::{Cache, Kind, Order};
use journal::Journal;

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod journal_tests;
#[cfg(test)]
mod tests;

pub const BLOCK: usize = 4096;
pub type Block = [u8; BLOCK];

/// The number of the top directory.
pub const ROOT: u32 = 2;

/// The largest file. The format allows for a bit more.
pub const MAX_SIZE: u64 = 1 << 40;

/// How many bits a block of one of the maps has.
const BITS: u32 = BLOCK as u32 * 8;
/// So that a change to all of the maps fits in a cache of 256 blocks. That's 10 GiB. Versions of
/// Minux from 2026 can't open a disk with more than 48, which is 6 GiB.
pub const MAX_GROUPS: u32 = 80;

const INODES_START: u32 = 1;
const DIRECT: usize = 12;
const POINTERS: u64 = BLOCK as u64 / 4;
const SECTORS: u32 = BLOCK as u32 / 512;

/// Where the superblock is in the first block.
const SUPER: usize = 1024;
const MAGIC: u16 = 0xef53;
/// The state of a disk that nothing is being written to.
const CLEAN: u16 = 1;

/// Features that a system must know to use the disk at all, and to change it.
const FILE_TYPES: u32 = 2;
/// The journal may have something that isn't in its place yet.
const NEEDS_JOURNAL: u32 = 4;
const FEWER_COPIES: u32 = 1;
const LARGE_FILES: u32 = 2;

/// A feature that others may ignore, if the one above isn't there.
const HAS_JOURNAL: u32 = 4;

/// Where an inode has the time when it was deleted. While it's in the list of those
/// without a name, that's the next one in there.
const DELETED: usize = 20;

const FILE_MODE: u16 = 0o100_644;
const DIRECTORY_MODE: u16 = 0o040_755;
const TYPE_MASK: u16 = 0o170_000;
/// What [`Ext2::set_mode`] keeps. The two others would let a program run as the owner of
/// its file on Linux, which is root for all files that this makes.
const PERMISSIONS: u16 = 0o1777;

/// The disk says that a directory has an index, which this doesn't keep up to date.
const HAS_INDEX: u32 = 0x1000;
/// Other ways to store a file, and files that nobody may change.
const UNSUPPORTED_FLAGS: u32 = 0x8_0000 | 0x1000_0000 | 0x10 | 0x20 | 0x4 | 0x800;

/// Somewhere to keep blocks.
pub trait Disk {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken>;
    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken>;
    /// Writes many different blocks, in any order. If it fails, any of them can be written.
    /// It's quickest if they're sorted.
    fn write_many(
        &mut self,
        blocks: &mut dyn Iterator<Item = (u32, &Block)>,
    ) -> Result<(), Broken> {
        for (block, data) in blocks {
            self.write(block, data)?;
        }
        Ok(())
    }
    /// Makes sure that everything written so far stays, even without power.
    fn flush(&mut self) -> Result<(), Broken>;
    /// Called before a block that was free gets used. A disk that is only a file on another
    /// one makes sure here that there is room for it.
    fn prepare(&mut self, _block: u32) -> Result<Room, Broken> {
        Ok(Room::Ready)
    }
}

/// What [`Disk::prepare`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Room {
    Ready,
    /// There is none for this block, and for all others before that one.
    NoneBefore(u32),
}

/// The disk doesn't work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// The disk is full, or a file is as large as it can get.
    Full,
    /// Something on the disk makes no sense.
    Damaged,
    Broken,
    /// It's not empty.
    NotEmpty,
    /// It's no ext2 disk, or one that uses something this doesn't know.
    Unsupported,
}

impl From<Broken> for Problem {
    fn from(_: Broken) -> Self {
        Self::Broken
    }
}

type Result<T, E = Problem> = core::result::Result<T, E>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    File,
    Directory,
    /// Links and devices, for example.
    Other,
}

/// What the disk knows about a file or directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inode {
    mode: u16,
    links: u16,
    flags: u32,
    size: u64,
    sectors: u32,
    modified: u32,
    pointers: [u32; DIRECT + 3],
}

impl Inode {
    fn new(mode: u16) -> Self {
        Self {
            mode,
            links: 1,
            flags: 0,
            size: 0,
            sectors: 0,
            modified: 0,
            pointers: [0; DIRECT + 3],
        }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// The permission bits. Nothing here looks at them.
    pub fn permissions(&self) -> u16 {
        self.mode & !TYPE_MASK
    }

    /// When its contents last changed, in seconds since 1970, as of when this was read.
    pub fn modified(&self) -> u32 {
        self.modified
    }

    /// How many names it has.
    pub fn links(&self) -> u16 {
        self.links
    }

    pub fn kind(&self) -> Type {
        match self.mode & TYPE_MASK {
            0o100_000 => Type::File,
            0o040_000 => Type::Directory,
            _ => Type::Other,
        }
    }

    /// Whether this can change its contents.
    pub fn is_supported(&self) -> bool {
        self.flags & UNSUPPORTED_FLAGS == 0
    }
}

/// The name from the [`Label`] of a disk, with zeros after it. All zeros if it isn't
/// ext2.
pub fn read_name(disk: &mut impl Disk) -> Result<[u8; 16], Broken> {
    let mut block = [0; BLOCK];
    disk.read(0, &mut block)?;
    let sb = &block[SUPER..];
    Ok(match get16(sb, 56) {
        MAGIC => core::array::from_fn(|i| sb[120 + i]),
        _ => [0; 16],
    })
}

pub struct Ext2<'a, D> {
    cache: Cache<'a, D>,
    blocks: u32,
    groups: u32,
    blocks_per_group: u32,
    inodes_per_group: u32,
    inode_size: usize,
    /// Where to look for free blocks first.
    look_at: u32,
    /// The time when the disk was last used, in seconds since 1970. There may be no
    /// better clock.
    start_time: u32,
    /// Whether it was in order when this started.
    was_clean: bool,
    /// Whether the disk says that it's in use, since the last [`Self::settle`].
    in_use: bool,
    /// Whether blocks were freed since the last [`Self::commit`]. Until then, the files
    /// that had them could come back, so they must keep their contents.
    freed: bool,
    journal: Option<Journal<'a>>,
    was_repeated: bool,
}

impl<'a, D: Disk> Ext2<'a, D> {
    /// Starts to use a disk with a number of blocks. The slots must be new, and there
    /// must be at least 96.
    pub fn open(disk: D, size: u32, slots: &'a mut [Slot]) -> Result<Self> {
        assert!(slots.len() >= 96);
        assert!(slots.len() <= journal::MAX_CHANGES);
        let mut fs = Self::read_super(Cache::new(disk, slots), size)?;
        if get32(&fs.cache.read(0)?[SUPER..], 92) & HAS_JOURNAL != 0 {
            if fs.finish_journal()? {
                fs.cache.clear();
                fs = Self::read_super(fs.cache, size)?;
                fs.was_repeated = true;
            }
            fs.start_journal()?;
            fs.free_unnamed()?;
        }
        Ok(fs)
    }

    fn read_super(mut cache: Cache<'a, D>, size: u32) -> Result<Self> {
        let block = cache.read(0)?;
        let sb = &block[SUPER..];
        let mut fs = Self {
            blocks: get32(sb, 4),
            groups: 0,
            blocks_per_group: get32(sb, 32),
            inodes_per_group: get32(sb, 40),
            inode_size: usize::from(get16(sb, 88)),
            look_at: 0,
            start_time: get32(sb, 48).max(get32(sb, 44)),
            was_clean: get16(sb, 58) == CLEAN,
            in_use: false,
            freed: false,
            journal: None,
            was_repeated: false,
            cache,
        };
        let sb = &fs.cache.read(0)?[SUPER..];
        let (incompatible, read_only) = (get32(sb, 96), get32(sb, 100));
        let supported = get16(sb, 56) == MAGIC
            && get32(sb, 76) == 1
            && get32(sb, 24) == 2
            && get32(sb, 20) == 0
            && incompatible & !NEEDS_JOURNAL == FILE_TYPES
            && read_only & !(FEWER_COPIES | LARGE_FILES) == 0
            && (incompatible & NEEDS_JOURNAL == 0 || get32(sb, 92) & HAS_JOURNAL != 0)
            && (8..=BITS).contains(&fs.blocks_per_group)
            && (8..=BITS).contains(&fs.inodes_per_group)
            && fs.inode_size.is_power_of_two()
            && (128..=BLOCK).contains(&fs.inode_size);
        if !supported {
            return Err(Problem::Unsupported);
        }
        if fs.blocks > size || fs.blocks < 8 {
            return Err(Problem::Damaged);
        }
        fs.groups = fs.blocks.div_ceil(fs.blocks_per_group);
        if fs.groups > MAX_GROUPS {
            return Err(Problem::Unsupported);
        }
        if get32(&fs.cache.read(0)?[SUPER..], 0) != fs.groups * fs.inodes_per_group
            || fs.inode(ROOT)?.kind() != Type::Directory
        {
            return Err(Problem::Damaged);
        }
        Ok(fs)
    }

    /// How many blocks there are, used or not.
    pub fn blocks(&self) -> u32 {
        self.blocks
    }

    /// How many files and directories fit, whether they are there or not.
    pub fn inodes(&self) -> u32 {
        self.groups * self.inodes_per_group
    }

    /// Whether everything was in order when it was opened.
    pub fn was_clean(&self) -> bool {
        self.was_clean
    }

    /// Whether the last use stopped in the middle, and the journal had to help.
    pub fn was_repeated(&self) -> bool {
        self.was_repeated
    }

    /// Runs an operation, which happens either completely or not at all.
    fn run<T>(&mut self, order: Order, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.make_way(order)?;
        self.begin()?;
        let result = f(self).and_then(|value| {
            if self.journal.is_none() {
                self.cache.write_changes(order)?;
            }
            Ok(value)
        });
        match result {
            Ok(_) => self.cache.keep(),
            Err(_) => self.cache.undo(),
        }
        result
    }

    /// Notes on the disk that it's being used.
    fn begin(&mut self) -> Result<()> {
        if self.in_use {
            return Ok(());
        }
        if self.journal.is_some() {
            self.write_super(|sb| put32(sb, 96, get32(sb, 96) | NEEDS_JOURNAL))?;
        } else {
            self.write_super(|sb| put16(sb, 58, 0))?;
        }
        self.in_use = true;
        Ok(())
    }

    /// Changes the superblock right away. Only for what the journal doesn't need.
    fn write_super(&mut self, change: impl FnOnce(&mut [u8])) -> Result<()> {
        let mut block = *self.cache.read(0)?;
        change(&mut block[SUPER..]);
        self.cache.write_now(0, &block)?;
        Ok(())
    }

    /// Whether there is something to [`Self::commit`].
    pub fn has_changes(&self) -> bool {
        match self.journal {
            Some(_) => self.cache.has_changes(),
            None => self.in_use,
        }
    }

    /// Makes all changes so far safe, even without power. If this fails, it can be tried
    /// again.
    pub fn commit(&mut self) -> Result<()> {
        match self.journal {
            Some(_) => self.commit_to_journal(),
            None => Ok(self.cache.flush()?),
        }
    }

    /// The same, and notes that the disk is in order. Call this when nothing happens.
    /// `seconds` is the time since the disk was opened.
    pub fn settle(&mut self, seconds: u32) -> Result<()> {
        if !self.in_use {
            return Ok(());
        }
        self.commit()?;
        if self.journal.is_some() {
            self.empty_journal()?;
            self.cache.flush()?;
        }
        let (blocks, inodes) = self.count_free()?;
        let (time, state) = (self.time(seconds), u16::from(self.was_clean) * CLEAN);
        self.write_super(|sb| {
            put32(sb, 12, blocks);
            put32(sb, 16, inodes);
            put32(sb, 48, time);
            put16(sb, 58, state);
            put32(sb, 96, get32(sb, 96) & !NEEDS_JOURNAL);
        })?;
        self.cache.flush()?;
        self.in_use = false;
        Ok(())
    }

    /// Says when this computer started, by a clock that may be wrong. It never goes back
    /// to before the last use.
    pub fn set_start_time(&mut self, seconds: u32) {
        self.start_time = self.start_time.max(seconds);
    }

    fn time(&self, seconds: u32) -> u32 {
        self.start_time.saturating_add(seconds)
    }

    /// Checks a pointer to a block. 0 means that there is none.
    fn pointer(&self, block: u32) -> Result<u32> {
        if block < self.blocks {
            Ok(block)
        } else {
            Err(Problem::Damaged)
        }
    }

    /// The block and the place in it where an inode is.
    fn find_inode(&mut self, number: u32) -> Result<(u32, usize)> {
        let i = number.checked_sub(INODES_START).ok_or(Problem::Damaged)?;
        let group = i / self.inodes_per_group;
        if group >= self.groups {
            return Err(Problem::Damaged);
        }
        let place = (i % self.inodes_per_group) as usize * self.inode_size;
        let table = self.group(group)?.inodes;
        let block = self.pointer(table.saturating_add((place / BLOCK) as u32))?;
        Ok((block, place % BLOCK))
    }

    pub fn inode(&mut self, number: u32) -> Result<Inode> {
        let (block, at) = self.find_inode(number)?;
        let raw = &self.cache.read(block)?[at..];
        let mode = get16(raw, 0);
        let high = match mode & TYPE_MASK {
            0o100_000 => u64::from(get32(raw, 108)),
            _ => 0,
        };
        Ok(Inode {
            mode,
            links: get16(raw, 26),
            flags: get32(raw, 32),
            size: u64::from(get32(raw, 4)) | high << 32,
            sectors: get32(raw, 28),
            modified: get32(raw, 16),
            pointers: core::array::from_fn(|i| get32(raw, 40 + 4 * i)),
        })
    }

    /// Writes what this knows about an inode, and leaves the rest alone.
    fn put_inode(&mut self, number: u32, inode: &Inode, seconds: u32) -> Result<()> {
        let (block, at) = self.find_inode(number)?;
        let time = self.time(seconds);
        let raw = &mut self.cache.change(block, Kind::Inode)?[at..];
        put16(raw, 0, inode.mode);
        put32(raw, 4, inode.size as u32);
        put32(raw, 12, time);
        put32(raw, 16, time);
        // Without a name, this is up to `lose_last_name`.
        if inode.links > 0 {
            put32(raw, DELETED, 0);
        }
        put16(raw, 26, inode.links);
        put32(raw, 28, inode.sectors);
        put32(raw, 32, inode.flags);
        for (i, pointer) in inode.pointers.iter().enumerate() {
            put32(raw, 40 + 4 * i, *pointer);
        }
        if inode.kind() == Type::File {
            put32(raw, 108, (inode.size >> 32) as u32);
        }
        Ok(())
    }

    /// The path to a block of a file: which pointer of the inode, and then which
    /// entry of each block of pointers. Also says how many of those there are.
    fn path(index: u64) -> Result<(usize, [usize; 3], usize)> {
        const LEVELS: [u64; 3] = [
            POINTERS,
            POINTERS * POINTERS,
            POINTERS * POINTERS * POINTERS,
        ];
        let Some(mut rest) = index.checked_sub(DIRECT as u64) else {
            return Ok((index as usize, [0; 3], 0));
        };
        for (level, count) in LEVELS.into_iter().enumerate() {
            if rest < count {
                let entry = |below: u64| (rest / below % POINTERS) as usize;
                let entries = match level {
                    0 => [entry(1), 0, 0],
                    1 => [entry(POINTERS), entry(1), 0],
                    _ => [entry(LEVELS[1]), entry(POINTERS), entry(1)],
                };
                return Ok((DIRECT + level, entries, level + 1));
            }
            rest -= count;
        }
        Err(Problem::Full)
    }

    /// The disk's block with a part of a file, or 0 if there is none.
    fn block_of(&mut self, inode: &Inode, index: u64) -> Result<u32> {
        let (first, entries, depth) = Self::path(index)?;
        let mut block = self.pointer(inode.pointers[first])?;
        for entry in &entries[..depth] {
            if block == 0 {
                return Ok(0);
            }
            block = get32(self.cache.read(block)?, 4 * entry);
            block = self.pointer(block)?;
        }
        Ok(block)
    }

    /// The same, but makes the block if there is none. Returns whether it's new.
    fn make_block_of(&mut self, inode: &mut Inode, index: u64) -> Result<(u32, bool)> {
        let (first, entries, depth) = Self::path(index)?;
        // Not halfway, so that a full disk leaves no trace.
        let mut missing = 0;
        let mut above = self.pointer(inode.pointers[first])?;
        for (level, entry) in entries[..depth].iter().enumerate() {
            if above == 0 {
                missing = depth - level + 1;
                break;
            }
            above = get32(self.cache.read(above)?, 4 * entry);
            above = self.pointer(above)?;
        }
        if above == 0 {
            missing = missing.max(1);
        }
        let mut new = [0; 4];
        for i in 0..missing {
            match self.allocate_block() {
                Ok(block) => new[i] = block,
                Err(problem) => {
                    for block in &new[..i] {
                        self.free_block(*block)?;
                    }
                    return Err(problem);
                }
            }
        }
        if missing == 0 {
            return Ok((above, false));
        }
        inode.sectors += missing as u32 * SECTORS;
        let mut new = new.into_iter();
        let mut next = || new.next().expect("counted above");
        if inode.pointers[first] == 0 {
            inode.pointers[first] = next();
            if depth > 0 {
                self.cache.fill_new(inode.pointers[first], Kind::Index)?;
            }
        }
        let mut block = inode.pointers[first];
        for (level, entry) in entries[..depth].iter().enumerate() {
            let below = get32(self.cache.read(block)?, 4 * entry);
            block = if below != 0 {
                below
            } else {
                let below = next();
                put32(self.cache.change(block, Kind::Index)?, 4 * entry, below);
                if level + 1 < depth {
                    self.cache.fill_new(below, Kind::Index)?;
                }
                below
            };
        }
        self.cache.fill_new(block, Kind::Data)?;
        Ok((block, true))
    }

    /// Gives a part of a file to `out`, in order and in parts, with the place of each
    /// from the start of the range. Returns how many bytes there were.
    pub fn read(
        &mut self,
        number: u32,
        offset: u64,
        length: usize,
        mut out: impl FnMut(usize, &[u8]),
    ) -> Result<usize> {
        let inode = self.inode(number)?;
        let length = inode.size.saturating_sub(offset).min(length as u64) as usize;
        for (at, index, start, end) in parts(offset, length) {
            match self.block_of(&inode, index)? {
                0 => out(at, &[0; BLOCK][start..end]),
                block => out(at, &self.cache.read(block)?[start..end]),
            }
        }
        Ok(length)
    }

    /// Has `input` fill in a part of a file, like [`Self::read`]. Returns how many
    /// bytes it did before the disk was full. Do at most 64 KiB at once.
    pub fn write(
        &mut self,
        number: u32,
        offset: u64,
        length: usize,
        seconds: u32,
        input: impl FnMut(usize, &mut [u8]),
    ) -> Result<usize> {
        assert!(length <= 16 * BLOCK);
        self.run(Order::Grow, |fs| {
            fs.write_parts(number, offset, length, seconds, input)
        })
    }

    fn write_parts(
        &mut self,
        number: u32,
        offset: u64,
        length: usize,
        seconds: u32,
        mut input: impl FnMut(usize, &mut [u8]),
    ) -> Result<usize> {
        let end = offset.checked_add(length as u64);
        if end.is_none_or(|end| end > MAX_SIZE) {
            return Err(Problem::Full);
        }
        let mut inode = self.inode(number)?;
        if offset > inode.size {
            self.clear_tail(&inode)?;
        }
        let mut done = length;
        for (at, index, start, end) in parts(offset, length) {
            let block = match self.make_block_of(&mut inode, index) {
                Ok((block, _)) => block,
                Err(Problem::Full) if at > 0 => {
                    done = at;
                    break;
                }
                Err(problem) => return Err(problem),
            };
            input(at, &mut self.cache.change(block, Kind::Data)?[start..end]);
        }
        inode.size = inode.size.max(offset + done as u64);
        if inode.size >> 31 != 0 {
            self.allow_large_files()?;
        }
        self.put_inode(number, &inode, seconds)?;
        Ok(done)
    }

    fn allow_large_files(&mut self) -> Result<()> {
        let features = get32(&self.cache.read(0)?[SUPER..], 100);
        if features & LARGE_FILES != 0 {
            return Ok(());
        }
        let sb = &mut self.cache.change(0, Kind::Map)?[SUPER..];
        put32(sb, 100, features | LARGE_FILES);
        Ok(())
    }

    /// What is in a file's last block after its end can be anything. It becomes zeros
    /// before the file grows past it.
    fn clear_tail(&mut self, inode: &Inode) -> Result<()> {
        let used = (inode.size % BLOCK as u64) as usize;
        if used == 0 {
            return Ok(());
        }
        let block = self.block_of(inode, inode.size / BLOCK as u64)?;
        if block != 0 {
            self.cache.change(block, Kind::Data)?[used..].fill(0);
        }
        Ok(())
    }

    /// Changes the permission bits, except for those that say to run as someone else.
    pub fn set_mode(&mut self, number: u32, mode: u16, seconds: u32) -> Result<()> {
        self.run(Order::Grow, |fs| fs.change_mode(number, mode, seconds))
    }

    fn change_mode(&mut self, number: u32, mode: u16, seconds: u32) -> Result<()> {
        let (block, at) = self.find_inode(number)?;
        let time = self.time(seconds);
        // The contents stay as they are, and so does the time when they changed.
        let raw = &mut self.cache.change(block, Kind::Inode)?[at..];
        let kind = get16(raw, 0) & TYPE_MASK;
        put16(raw, 0, kind | mode & PERMISSIONS);
        put32(raw, 12, time);
        Ok(())
    }

    /// Cuts off the end of a file, or adds zeros there.
    pub fn resize(&mut self, number: u32, size: u64, seconds: u32) -> Result<()> {
        if size > MAX_SIZE {
            return Err(Problem::Full);
        }
        let mut inode = self.inode(number)?;
        if size >= inode.size {
            return self.run(Order::Grow, |fs| {
                fs.clear_tail(&inode)?;
                if size >> 31 != 0 {
                    fs.allow_large_files()?;
                }
                inode.size = size;
                fs.put_inode(number, &inode, seconds)
            });
        }
        self.run(Order::Shrink, |fs| {
            fs.cut(&mut inode, size)?;
            inode.size = size;
            fs.put_inode(number, &inode, seconds)
        })
    }

    /// Frees all blocks after the first `size` bytes.
    fn cut(&mut self, inode: &mut Inode, size: u64) -> Result<()> {
        let keep = size.div_ceil(BLOCK as u64);
        let mut start = 0;
        let mut freed = 0;
        for i in 0..inode.pointers.len() {
            let height = (i + 1).saturating_sub(DIRECT) as u32;
            let span = POINTERS.pow(height);
            let block = self.pointer(inode.pointers[i])?;
            if block != 0 && keep < start + span {
                freed += self.cut_below(block, height, keep.saturating_sub(start))?;
                if keep <= start {
                    inode.pointers[i] = 0;
                }
            }
            start += span;
        }
        inode.sectors = inode.sectors.saturating_sub(freed * SECTORS);
        Ok(())
    }

    /// Frees all but the first `keep` blocks of contents under a block, and the block
    /// itself if none are left. Returns how many that were.
    fn cut_below(&mut self, block: u32, height: u32, keep: u64) -> Result<u32> {
        let mut freed = 0;
        if height > 0 {
            let each = POINTERS.pow(height - 1);
            for i in keep / each..POINTERS {
                let at = 4 * i as usize;
                let below = get32(self.cache.read(block)?, at);
                if below == 0 {
                    continue;
                }
                let below = self.pointer(below)?;
                let keep_below = keep.saturating_sub(i * each);
                freed += self.cut_below(below, height - 1, keep_below)?;
                // If the whole block goes, nothing will look at it again.
                if keep_below == 0 && keep > 0 {
                    put32(self.cache.change(block, Kind::Index)?, at, 0);
                }
            }
        }
        if keep == 0 {
            self.free_block(block)?;
            freed += 1;
        }
        Ok(freed)
    }

    /// Frees a file or directory that has no name left. Until this is called, its
    /// contents can still be used.
    pub fn free(&mut self, number: u32, seconds: u32) -> Result<()> {
        let mut inode = self.inode(number)?;
        if inode.links != 0 {
            return Ok(());
        }
        self.run(Order::Shrink, |fs| {
            fs.cut(&mut inode, 0)?;
            inode.size = 0;
            fs.put_inode(number, &inode, seconds)?;
            fs.leave_unnamed(number, seconds)?;
            fs.free_inode(number, inode.kind() == Type::Directory)
        })
    }
}

/// Splits a range at the ends of blocks. Returns where each part is in the range,
/// which block of the file it's in, and where it starts and ends in there.
fn parts(offset: u64, length: usize) -> impl Iterator<Item = (usize, u64, usize, usize)> {
    let mut at = 0;
    core::iter::from_fn(move || {
        if at == length {
            return None;
        }
        let place = offset + at as u64;
        let start = (place % BLOCK as u64) as usize;
        let end = BLOCK.min(start + (length - at));
        let part = (at, place / BLOCK as u64, start, end);
        at += end - start;
        Some(part)
    })
}

fn get16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn get32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(core::array::from_fn(|i| bytes[at + i]))
}

fn put16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
