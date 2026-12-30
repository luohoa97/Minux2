//! The journal, in the format of ext3.
//!
//! Changes collect in the cache. A commit first writes data to its place, and all other
//! changed blocks to the journal, and waits until the disk really has them. Then it adds
//! one block that says that they are complete, waits again, and only then writes them to
//! their places. If the computer stops before that one block, the changes never happened.
//! After it, the next start copies them from the journal.
//!
//! Unlike Linux, this finishes one commit before it starts another, and uses the two
//! halves of the journal in turn. The superblock of the journal says where the last one
//! is, until the next one is complete. So that must not write to the same half. Since there is never
//! more than one commit to repeat, this never writes a list of blocks to leave out. It
//! can read those of Linux.

use crate::{
    BLOCK, Block, Broken, Cache, DELETED, Disk, Ext2, HAS_JOURNAL, Inode, NEEDS_JOURNAL, Problem,
    Result, SUPER, Type,
    cache::{KINDS, Kind, Order, Slot},
    get16, get32, put16, put32,
};

/// Every block that isn't a copy starts with this, what it is, and the number of its
/// commit. All numbers in the journal have the highest byte first.
const MAGIC: u32 = 0xc03b_3998;
const LIST: u32 = 1;
const COMMIT: u32 = 2;
const SUPERBLOCK: u32 = 4;
const LEFT_OUT: u32 = 5;
const HEADER: usize = 12;

/// The copy starts with zeros in place of [`MAGIC`].
const ESCAPED: u16 = 1;
/// There is no ID after this entry of a list.
const SAME_ID: u16 = 2;
const LAST: u16 = 8;
const ENTRY: usize = 8;
const ID: usize = 16;

/// How large a journal is that this makes. No smaller one is allowed.
const BLOCKS: u32 = 1024;
const SIZE: u64 = BLOCKS as u64 * BLOCK as u64;
const HALF: u32 = BLOCKS / 2;
/// How many blocks fit in one commit.
pub const MAX_CHANGES: usize = (BLOCK - HEADER - ID) / ENTRY;
const _: () = assert!(MAX_CHANGES + 2 < HALF as usize);

/// The usual inode for it.
const INODE: u32 = 8;
const MODE: u16 = 0o100_600;

/// How many lists of blocks to leave out this can read.
const MAX_LISTS: usize = 256;

pub struct Journal<'a> {
    /// Where the first [`BLOCKS`] blocks are on the disk.
    places: &'a mut Slot,
    id: [u8; ID],
    /// The number of the next commit.
    number: u32,
    second_half: bool,
    /// The journal has a complete commit, but not everything in it is in its place. It
    /// must not change before that.
    is_writing_back: bool,
}

impl Journal<'_> {
    fn place(&self, i: u32) -> u32 {
        get32(&self.places.data, 4 * i as usize)
    }

    /// Where the next commit starts.
    fn start(&self) -> u32 {
        if self.second_half { HALF } else { 1 }
    }
}

fn get_big(bytes: &[u8], at: usize) -> u32 {
    get32(bytes, at).swap_bytes()
}

fn put_big(bytes: &mut [u8], at: usize, value: u32) {
    put32(bytes, at, value.swap_bytes());
}

fn header(block: &mut Block, kind: u32, number: u32) {
    block.fill(0);
    for (i, value) in [MAGIC, kind, number].into_iter().enumerate() {
        put_big(block, 4 * i, value);
    }
}

fn superblock(block: &mut Block, start: u32, number: u32, id: &[u8; ID]) {
    header(block, SUPERBLOCK, 0);
    for (at, value) in [
        (12, BLOCK as u32),
        (16, BLOCKS),
        (20, 1),
        (24, number),
        (28, start),
        // One file system uses it.
        (64, 1),
    ] {
        put_big(block, at, value);
    }
    block[48..][..ID].copy_from_slice(id);
}

/// A copy of a block in the journal.
struct Copy {
    place: u32,
    escaped: bool,
}

/// The entries of a list.
fn copies(list: &Block) -> impl Iterator<Item = Copy> {
    let mut at = HEADER;
    let mut done = false;
    core::iter::from_fn(move || {
        if done || at + ENTRY > BLOCK {
            return None;
        }
        let flags = get16(list, at + 6).swap_bytes();
        let copy = Copy {
            place: get_big(list, at),
            escaped: flags & ESCAPED != 0,
        };
        at += ENTRY;
        if flags & SAME_ID == 0 {
            at += ID;
        }
        done = flags & LAST != 0;
        Some(copy)
    })
}

/// What the journal says about itself.
struct Log {
    inode: Inode,
    length: u32,
    first: u32,
    start: u32,
    number: u32,
}

impl Log {
    fn after(&self, at: u32, count: u32) -> u32 {
        let at = at + count;
        match at < self.length {
            true => at,
            false => at - self.length + self.first,
        }
    }
}

/// The commits that are complete, and which blocks not to copy.
struct Found {
    end: u32,
    lists: [u32; MAX_LISTS],
    count: usize,
}

impl<'a, D: Disk> Ext2<'a, D> {
    pub fn has_journal(&self) -> bool {
        self.journal.is_some()
    }

    fn read_log(&mut self) -> Result<Log> {
        let sb = &self.cache.read(0)?[SUPER..];
        let (number, elsewhere) = (get32(sb, 224), get32(sb, 228));
        if elsewhere != 0 {
            return Err(Problem::Unsupported);
        }
        let inode = self.inode(number)?;
        if inode.kind() != Type::File || !inode.is_supported() {
            return Err(Problem::Damaged);
        }
        let place = self.log_block(&inode, 0)?;
        let block = self.cache.read(place)?;
        let get = |at| get_big(block, at);
        let log = Log {
            inode,
            length: get(16),
            first: get(20),
            start: get(28),
            number: get(24),
        };
        let supported = get(0) == MAGIC
            && get(4) == SUPERBLOCK
            && get(12) == BLOCK as u32
            // The only feature is the list of blocks to leave out.
            && get(40) & !1 == 0
            && get(44) == 0;
        if !supported {
            return Err(Problem::Unsupported);
        }
        let makes_sense = log.length >= BLOCKS
            && u64::from(log.length) * BLOCK as u64 <= inode.size
            && log.first == 1
            && log.start < log.length;
        makes_sense.then_some(log).ok_or(Problem::Damaged)
    }

    fn log_block(&mut self, inode: &Inode, i: u32) -> Result<u32> {
        match self.block_of(inode, i.into())? {
            0 => Err(Problem::Damaged),
            place => Ok(place),
        }
    }

    /// Repeats what the journal has. Returns whether there was something to do.
    pub(crate) fn finish_journal(&mut self) -> Result<bool> {
        let log = self.read_log()?;
        let marked = get32(&self.cache.read(0)?[SUPER..], 96) & NEEDS_JOURNAL != 0;
        if log.start == 0 && !marked {
            return Ok(false);
        }
        let mut next = log.number;
        if log.start != 0 {
            let found = self.look_through(&log)?;
            self.copy_back(&log, &found)?;
            self.cache.flush()?;
            next = found.end.wrapping_add(1);
        }
        let place = self.log_block(&log.inode, 0)?;
        let mut block = *self.cache.read(place)?;
        put_big(&mut block, 24, next);
        put_big(&mut block, 28, 0);
        self.cache.write_now(place, &block)?;
        self.cache.flush()?;
        // What was in the cache is from before.
        self.cache.clear();
        self.write_super(|sb| put32(sb, 96, get32(sb, 96) & !NEEDS_JOURNAL))?;
        self.cache.flush()?;
        Ok(true)
    }

    fn look_through(&mut self, log: &Log) -> Result<Found> {
        let mut found = Found {
            end: log.number,
            lists: [0; MAX_LISTS],
            count: 0,
        };
        let mut complete = 0;
        let (mut at, mut left) = (log.start, log.length);
        while left > 0 {
            let place = self.log_block(&log.inode, at)?;
            let block = self.cache.read(place)?;
            if get_big(block, 0) != MAGIC || get_big(block, 8) != found.end {
                break;
            }
            let mut size = 1;
            match get_big(block, 4) {
                LIST => size += copies(block).count() as u32,
                COMMIT => {
                    found.end = found.end.wrapping_add(1);
                    complete = found.count;
                }
                LEFT_OUT => {
                    let list = found.lists.get_mut(found.count);
                    *list.ok_or(Problem::Unsupported)? = place;
                    found.count += 1;
                }
                _ => break,
            }
            at = log.after(at, size);
            left = left.saturating_sub(size);
        }
        found.count = complete;
        Ok(found)
    }

    fn copy_back(&mut self, log: &Log, found: &Found) -> Result<()> {
        let (mut at, mut number) = (log.start, log.number);
        while number != found.end {
            let place = self.log_block(&log.inode, at)?;
            let list = *self.cache.read(place)?;
            at = log.after(at, 1);
            match get_big(&list, 4) {
                COMMIT => number = number.wrapping_add(1),
                LIST => {
                    for Copy { place, escaped } in copies(&list) {
                        let from = self.log_block(&log.inode, at)?;
                        at = log.after(at, 1);
                        if self.is_left_out(found, place, number)? {
                            continue;
                        }
                        let place = self.pointer(place)?;
                        let mut block = *self.cache.read(from)?;
                        if escaped {
                            put_big(&mut block, 0, MAGIC);
                        }
                        self.cache.disk.write(place, &block)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Whether this or a later commit says that a block now has something else.
    fn is_left_out(&mut self, found: &Found, wanted: u32, number: u32) -> Result<bool> {
        for list in &found.lists[..found.count] {
            let list = self.cache.read(*list)?;
            let end = (get_big(list, HEADER) as usize).min(BLOCK);
            let mut blocks = (HEADER + 4..end).step_by(4).filter(|at| at + 4 <= end);
            let is_later = get_big(list, 8).wrapping_sub(number) < 1 << 31;
            if is_later && blocks.any(|at| get_big(list, at) == wanted) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Uses the journal from now on. There must be nothing in it.
    pub(crate) fn start_journal(&mut self) -> Result<()> {
        let log = self.read_log()?;
        let place = self.log_block(&log.inode, 0)?;
        let id = core::array::from_fn(|i| match self.cache.read(place) {
            Ok(block) => block[48 + i],
            Err(_) => 0,
        });
        let places = self.cache.take_slot();
        for i in 0..BLOCKS {
            let place = self.log_block(&log.inode, i)?;
            put32(&mut places.data, 4 * i as usize, place);
        }
        self.journal = Some(Journal {
            places,
            id,
            number: log.number,
            second_half: false,
            is_writing_back: false,
        });
        Ok(())
    }

    /// Adds a journal to a disk without one. If this fails or stops at any moment, the
    /// disk still works as before, and the next try goes on from there.
    pub fn add_journal(&mut self) -> Result<()> {
        assert!(!self.has_journal());
        // An earlier try may have come this far. It's a normal file without a name, until
        // the superblock says what it is.
        let old = self.inode(INODE)?;
        if old.mode != MODE || old.size != SIZE {
            // It shouldn't fill the disk.
            if self.count_free()?.0 < 2 * BLOCKS {
                return Err(Problem::Full);
            }
            self.begin()?;
            let made = self.make_journal_file();
            match made {
                Ok(()) => self.cache.keep(),
                Err(_) => self.cache.undo(),
            }
            made?;
        }
        let id = {
            let sb = &self.cache.read(0)?[SUPER..];
            core::array::from_fn(|i| sb[104 + i])
        };
        self.write(INODE, 0, BLOCK, 0, |_, block| {
            superblock(block.try_into().expect("it's a whole one"), 0, 1, &id);
        })?;
        self.settle(0)?;
        let inode = self.inode(INODE)?;
        self.write_super(|sb| {
            put32(sb, 92, get32(sb, 92) | HAS_JOURNAL);
            put32(sb, 224, INODE);
            // A copy of the inode, for repairs.
            sb[253] = 1;
            for (i, pointer) in inode.pointers.iter().enumerate() {
                put32(sb, 268 + 4 * i, *pointer);
            }
            put32(sb, 268 + 4 * 15, (inode.size >> 32) as u32);
            put32(sb, 268 + 4 * 16, inode.size as u32);
        })?;
        self.cache.flush()?;
        self.start_journal()
    }

    /// Makes the file for the journal, with only zeros. In contrast to [`Self::write`],
    /// this is safe if the power fails, because the next try must not find half of it.
    fn make_journal_file(&mut self) -> Result<()> {
        let mut inode = Inode::new(MODE);
        inode.size = SIZE;
        for i in 0..BLOCKS {
            self.make_block_of(&mut inode, i.into())?;
            if i % 16 == 15 {
                self.cache.write_new_data()?;
            }
        }
        self.put_inode(INODE, &inode, 0)?;
        for kind in KINDS {
            self.cache.write_kind(kind)?;
            self.cache.flush()?;
        }
        Ok(())
    }

    /// Says that there is nothing to repeat. That must be so.
    pub(crate) fn empty_journal(&mut self) -> Result<()> {
        let journal = self.journal.as_ref().expect("only called with one");
        Ok(write_start(&mut self.cache, journal, 0)?)
    }

    /// Makes sure that the next operation finds what it needs.
    pub(crate) fn make_way(&mut self, order: Order) -> Result<()> {
        let Some(journal) = &self.journal else {
            return Ok(());
        };
        if journal.is_writing_back || self.freed && order == Order::Grow {
            return self.commit_to_journal();
        }
        // Each block may need a second slot, to undo the change.
        let needed = 2 * (self.groups as usize + 32);
        // That includes data which goes away before it was on the disk.
        let data = match order {
            Order::Grow => 0,
            Order::Shrink => self.cache.changed_data(),
        };
        if self.cache.free_slots() < needed + data && self.cache.has_changes() {
            // Nothing points to new data yet, so it can go first.
            self.cache.write_data()?;
            if self.cache.free_slots() < needed {
                self.commit_to_journal()?;
            }
        }
        Ok(())
    }

    pub(crate) fn commit_to_journal(&mut self) -> Result<()> {
        let journal = self.journal.as_mut().expect("only called with one");
        if !self.cache.has_changes() {
            // Freed blocks always come with other changes.
            return Ok(());
        }
        if !journal.is_writing_back {
            self.cache.write_data()?;
            write_copies(&mut self.cache, journal)?;
            self.cache.flush()?;
            // Even if the next write fails, it may have worked.
            journal.is_writing_back = true;
        }
        // The disk is marked as in use by now, so Linux looks at this too.
        write_start(&mut self.cache, journal, journal.start())?;
        let (disk, blocks) = self.cache.for_journal();
        let mut commit = [0; BLOCK];
        header(&mut commit, COMMIT, journal.number);
        let end = journal.start() + 1 + blocks.count() as u32;
        disk.write(journal.place(end), &commit)?;
        self.cache.flush()?;

        self.cache.write_back()?;
        self.cache.flush()?;

        self.cache.forget_changes();
        self.freed = false;
        journal.number = journal.number.wrapping_add(1);
        journal.second_half = !journal.second_half;
        journal.is_writing_back = false;
        Ok(())
    }

    /// Notes that a file or directory has no name left. The disk has a list of those, to
    /// free them if the computer stops before [`Self::free`].
    pub(crate) fn lose_last_name(&mut self, number: u32, seconds: u32) -> Result<()> {
        let next = match self.journal {
            Some(_) => {
                let sb = &mut self.cache.change(0, Kind::Map)?[SUPER..];
                let next = get32(sb, UNNAMED);
                put32(sb, UNNAMED, number);
                next
            }
            // Without a journal, it couldn't be right all the time.
            None => self.time(seconds),
        };
        self.put_deleted(number, next)
    }

    fn put_deleted(&mut self, number: u32, value: u32) -> Result<()> {
        let (block, at) = self.find_inode(number)?;
        put32(self.cache.change(block, Kind::Inode)?, at + DELETED, value);
        Ok(())
    }

    fn get_deleted(&mut self, number: u32) -> Result<u32> {
        let (block, at) = self.find_inode(number)?;
        Ok(get32(self.cache.read(block)?, at + DELETED))
    }

    /// Takes something out of the list again.
    pub(crate) fn leave_unnamed(&mut self, number: u32, seconds: u32) -> Result<()> {
        let mut before = None;
        let mut here = get32(&self.cache.read(0)?[SUPER..], UNNAMED);
        // On a damaged disk, it could be a circle.
        for _ in 0..self.groups * self.inodes_per_group {
            if here == 0 || here == number {
                break;
            }
            before = Some(here);
            here = self.get_deleted(here)?;
        }
        if here == number {
            let next = self.get_deleted(number)?;
            match before {
                Some(before) => self.put_deleted(before, next)?,
                None => put32(
                    &mut self.cache.change(0, Kind::Map)?[SUPER..],
                    UNNAMED,
                    next,
                ),
            }
        }
        self.put_deleted(number, self.time(seconds))
    }

    /// Frees what was still open when the computer stopped.
    pub(crate) fn free_unnamed(&mut self) -> Result<()> {
        for _ in 0..self.groups * self.inodes_per_group {
            let number = get32(&self.cache.read(0)?[SUPER..], UNNAMED);
            if number == 0 {
                return Ok(());
            }
            let inode = self.inode(number)?;
            if inode.links == 0 {
                self.free(number, 0)?;
                continue;
            }
            // Linux also has files there while it cuts off their end.
            self.run(Order::Shrink, |fs| {
                let next = fs.get_deleted(number)?;
                let (mut inode, size) = (inode, inode.size);
                fs.cut(&mut inode, size)?;
                fs.put_inode(number, &inode, 0)?;
                put32(&mut fs.cache.change(0, Kind::Map)?[SUPER..], UNNAMED, next);
                Ok(())
            })?;
        }
        Err(Problem::Damaged)
    }
}

/// Where the superblock has the first inode without a name.
const UNNAMED: usize = 232;

/// Says which block of the journal has the next commit, or 0 for none.
fn write_start<D: Disk>(cache: &mut Cache<D>, journal: &Journal, start: u32) -> Result<(), Broken> {
    let place = journal.place(0);
    // Linux may use more of its fields.
    let mut block = *cache.read(place)?;
    put_big(&mut block, 24, journal.number);
    put_big(&mut block, 28, start);
    cache.write_now(place, &block)
}

fn write_copies<D: Disk>(cache: &mut Cache<D>, journal: &Journal) -> Result<(), Broken> {
    let mut list = [0; BLOCK];
    header(&mut list, LIST, journal.number);
    let mut at = HEADER;
    let mut last = 0;
    for (i, (place, block)) in cache.for_journal().1.enumerate() {
        let mut flags = if i == 0 { 0 } else { SAME_ID };
        if get_big(block, 0) == MAGIC {
            flags |= ESCAPED;
            // Only until it's written.
            put_big(block, 0, 0);
        }
        put_big(&mut list, at, place);
        put16(&mut list, at + 6, flags.swap_bytes());
        last = at + 6;
        at += ENTRY;
        if i == 0 {
            list[at..][..ID].copy_from_slice(&journal.id);
            at += ID;
        }
    }
    let flags = get16(&list, last) | LAST.swap_bytes();
    put16(&mut list, last, flags);

    let written = {
        let (disk, blocks) = cache.for_journal();
        let blocks = blocks.map(|(_, block)| &*block);
        let all = core::iter::once(&list).chain(blocks);
        disk.write_many(&mut (journal.start()..).map(|i| journal.place(i)).zip(all))
    };
    for (copy, (_, block)) in copies(&list).zip(cache.for_journal().1) {
        if copy.escaped {
            put_big(block, 0, MAGIC);
        }
    }
    written
}
