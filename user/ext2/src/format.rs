//! Makes new, empty disks.

use crate::{
    BITS, BLOCK, Block, Broken, CLEAN, DIRECTORY_MODE, Disk, Ext2, FEWER_COPIES, FILE_TYPES,
    INODES_START, LARGE_FILES, MAGIC, MAX_GROUPS, Problem, ROOT, Result, Room, SECTORS, SUPER,
    directory::first_block, get32, put16, put32, space::GROUPS,
};
use core::ops::Range;

/// What tells a disk apart from others.
pub struct Label<'a> {
    /// Up to 16 bytes.
    pub name: &'a str,
    /// Random.
    pub id: [u8; 16],
    /// In seconds since 1970.
    pub time: u32,
    /// How many files and directories fit in each 128 MB, a multiple of 16. Each takes 256
    /// bytes, whether it's there or not. Usually [`INODES`].
    pub inodes: u32,
}

/// The usual number for a [`Label`].
pub const INODES: u32 = 8192;

const INODE_SIZE: usize = 256;
/// Where `e2fsck` puts what it finds without a name.
const LOST_AND_FOUND: u32 = 11;
const LOST_BLOCKS: u32 = 4;

/// Some groups have a copy of the superblock and of the block after it.
fn has_copy(group: u32) -> bool {
    let is_power_of = |base: u32| {
        let mut power = base;
        while power < group {
            power *= base;
        }
        power == group
    };
    group <= 1 || is_power_of(3) || is_power_of(5) || is_power_of(7)
}

/// Features that only say something to those who make a disk larger: room for that behind the
/// list of groups, and another choice of groups with copies.
const OTHER_LAYOUTS: u32 = 0x10 | 0x200;

struct Layout {
    first: u32,
    /// How many blocks there are.
    size: u32,
    /// How many are taken by what each group has.
    taken: u32,
    /// How many of those are for inodes, at the end.
    table: u32,
}

impl Layout {
    fn new(group: u32, blocks: u32, table: u32) -> Self {
        let first = group * BITS;
        Self {
            first,
            size: BITS.min(blocks - first),
            taken: u32::from(has_copy(group)) * 2 + 2 + table,
            table,
        }
    }

    fn block_map(&self) -> u32 {
        self.first + self.taken - self.table - 2
    }
}

/// How many blocks the inodes of a group take.
fn table_size(inodes: u32) -> u32 {
    inodes * INODE_SIZE as u32 / BLOCK as u32
}

/// How much of a disk gets used.
fn usable(blocks: u32) -> u32 {
    // A small rest isn't worth the tables it would need.
    match blocks % BITS {
        rest @ ..1024 => blocks - rest,
        _ => blocks,
    }
}

/// The blocks that are taken from the start on a disk of that size, and with that many inodes
/// in each group. [`format()`] only writes
/// some of them, and needs zeros in the others.
pub fn tables(blocks: u32, inodes: u32) -> impl Iterator<Item = Range<u32>> {
    let blocks = usable(blocks);
    (0..blocks.div_ceil(BITS)).map(move |group| {
        let layout = Layout::new(group, blocks, table_size(inodes));
        let more = if group == 0 { 1 + LOST_BLOCKS } else { 0 };
        layout.first..layout.first + layout.taken + more
    })
}

/// Makes an empty file system. The disk must have zeros in all [`tables`], and at least 1024
/// blocks and at most [`MAX_GROUPS`] groups of 32768. A few at the end may stay unused.
pub fn format(disk: &mut impl Disk, blocks: u32, label: &Label) -> Result<(), Broken> {
    let blocks = usable(blocks);
    let groups = blocks.div_ceil(BITS);
    assert!((1..=MAX_GROUPS).contains(&groups));
    let inodes = label.inodes;
    assert!((16..=BITS).contains(&inodes) && inodes.is_multiple_of(16));
    let size = table_size(inodes);

    let mut table = [0; BLOCK];
    let mut free_blocks = 0;
    for group in 0..groups {
        let layout = Layout::new(group, blocks, size);
        let (used_blocks, used_inodes, directories) = match group {
            0 => (layout.taken + 1 + LOST_BLOCKS, LOST_AND_FOUND, 2),
            _ => (layout.taken, 0, 0),
        };
        let mut map = [0; BLOCK];
        set_bits(&mut map, 0, used_blocks);
        set_bits(&mut map, layout.size, BITS);
        disk.write(layout.block_map(), &map)?;
        map.fill(0);
        set_bits(&mut map, 0, used_inodes);
        set_bits(&mut map, inodes, BITS);
        disk.write(layout.block_map() + 1, &map)?;

        let raw = &mut table[32 * group as usize..];
        put32(raw, 0, layout.block_map());
        put32(raw, 4, layout.block_map() + 1);
        put32(raw, 8, layout.block_map() + 2);
        put16(raw, 12, (layout.size - used_blocks) as u16);
        put16(raw, 14, (inodes - used_inodes) as u16);
        put16(raw, 16, directories);
        free_blocks += layout.size - used_blocks;
    }
    first_directories(disk, &Layout::new(0, blocks, size), label.time)?;

    let mut first = [0; BLOCK];
    let sb = &mut first[SUPER..];
    put32(sb, 0, groups * inodes);
    put32(sb, 4, blocks);
    put32(sb, 12, free_blocks);
    put32(sb, 16, groups * inodes - LOST_AND_FOUND);
    put32(sb, 24, 2); // 1024 << 2 is the size of a block
    put32(sb, 28, 2);
    put32(sb, 32, BITS);
    put32(sb, 36, BITS);
    put32(sb, 40, inodes);
    put32(sb, 48, label.time);
    put16(sb, 54, u16::MAX); // no check after some number of uses
    put16(sb, 56, MAGIC);
    put16(sb, 58, CLEAN);
    put16(sb, 60, 1); // go on after errors
    put32(sb, 64, label.time);
    put32(sb, 76, 1); // the version with the fields below
    put32(sb, 84, LOST_AND_FOUND);
    put16(sb, 88, INODE_SIZE as u16);
    put32(sb, 96, FILE_TYPES);
    put32(sb, 100, FEWER_COPIES | LARGE_FILES);
    sb[104..120].copy_from_slice(&label.id);
    let name = &label.name.as_bytes()[..label.name.len().min(16)];
    sb[120..][..name.len()].copy_from_slice(name);
    put32(sb, 264, label.time);
    put16(sb, 348, 32);
    put16(sb, 350, 32);

    write_copies(disk, &first, &table, groups)?;
    disk.write(GROUPS, &table)?;
    // Last, so that an unfinished one doesn't look like a file system.
    disk.write(0, &first)?;
    disk.flush()
}

impl<D: Disk> Ext2<'_, D> {
    /// Makes the file system larger, up to that many blocks, which must be a multiple of 32768.
    /// The disk must have them, with zeros in all that are new. If this fails or stops at any
    /// moment, the disk still works as before, and the next try may start again.
    pub fn grow(&mut self, blocks: u32) -> Result<()> {
        // Then there is nothing in the journal, and everything is in its place.
        self.settle(0)?;
        let sb = &self.cache.read(0)?[SUPER..];
        let supported = get32(sb, 92) & OTHER_LAYOUTS == 0
            && get32(sb, 100) & FEWER_COPIES != 0
            && self.was_clean
            && self.blocks_per_group == BITS
            && self.blocks.is_multiple_of(BITS)
            && (self.inodes_per_group as usize * self.inode_size).is_multiple_of(BLOCK);
        let groups = blocks / BITS;
        if !supported || !blocks.is_multiple_of(BITS) || groups > MAX_GROUPS {
            return Err(Problem::Unsupported);
        }
        if groups <= self.groups {
            return Ok(());
        }

        let table = (self.inodes_per_group as usize * self.inode_size / BLOCK) as u32;
        let mut list = *self.cache.read(GROUPS)?;
        let mut free = 0;
        for group in self.groups..groups {
            let layout = Layout::new(group, blocks, table);
            for block in layout.first..layout.first + layout.taken {
                if self.cache.disk.prepare(block)? != Room::Ready {
                    return Err(Problem::Full);
                }
            }
            let mut map = [0; BLOCK];
            set_bits(&mut map, 0, layout.taken);
            self.cache.disk.write(layout.block_map(), &map)?;
            map.fill(0);
            set_bits(&mut map, self.inodes_per_group, BITS);
            self.cache.disk.write(layout.block_map() + 1, &map)?;

            let raw = &mut list[32 * group as usize..][..32];
            raw.fill(0);
            put32(raw, 0, layout.block_map());
            put32(raw, 4, layout.block_map() + 1);
            put32(raw, 8, layout.block_map() + 2);
            put16(raw, 12, (layout.size - layout.taken) as u16);
            put16(raw, 14, self.inodes_per_group as u16);
            free += layout.size - layout.taken;
        }
        self.cache.flush()?;
        // Nobody looks at these before the superblock says that they're there.
        self.cache.write_now(GROUPS, &list)?;
        self.cache.flush()?;
        let inodes = groups * self.inodes_per_group;
        let new_inodes = inodes - self.inodes();
        // All of this is in the same sector.
        self.write_super(|sb| {
            put32(sb, 0, inodes);
            put32(sb, 4, blocks);
            put32(sb, 12, get32(sb, 12) + free);
            put32(sb, 16, get32(sb, 16) + new_inodes);
        })?;
        self.cache.flush()?;
        self.blocks = blocks;
        self.groups = groups;

        let first = *self.cache.read(0)?;
        write_copies(&mut self.cache.disk, &first, &list, groups)?;
        Ok(self.cache.flush()?)
    }
}

/// Writes the copies of the first two blocks, which are for repairs.
fn write_copies(
    disk: &mut impl Disk,
    first: &Block,
    list: &Block,
    groups: u32,
) -> Result<(), Broken> {
    for group in (1..groups).filter(|group| has_copy(*group)) {
        // They start at the start of their block, and say where they are.
        let mut copy = [0; BLOCK];
        copy[..1024].copy_from_slice(&first[SUPER..2 * SUPER]);
        put16(&mut copy, 90, group as u16);
        disk.write(group * BITS, &copy)?;
        disk.write(group * BITS + 1, list)?;
    }
    Ok(())
}

fn set_bits(map: &mut Block, start: u32, end: u32) {
    for bit in start..end {
        map[(bit / 8) as usize] |= 1 << (bit % 8);
    }
}

fn first_directories(disk: &mut impl Disk, layout: &Layout, time: u32) -> Result<(), Broken> {
    let (root, lost) = (layout.taken, layout.taken + 1);
    let mut inodes = [0; BLOCK];
    let mut add = |number: u32, links, first: u32, count: u32| {
        let raw = &mut inodes[(number - INODES_START) as usize * INODE_SIZE..];
        put16(raw, 0, DIRECTORY_MODE);
        put32(raw, 4, count * BLOCK as u32);
        for at in [8, 12, 16, 144] {
            put32(raw, at, time);
        }
        put16(raw, 26, links);
        put32(raw, 28, count * SECTORS);
        for i in 0..count {
            put32(raw, 40 + 4 * i as usize, first + i);
        }
        put16(raw, 128, 32);
    };
    add(ROOT, 3, root, 1);
    add(LOST_AND_FOUND, 2, lost, LOST_BLOCKS);
    disk.write(layout.block_map() + 2, &inodes)?;

    let mut block = [0; BLOCK];
    first_block(&mut block, ROOT, ROOT);
    let name = b"lost+found";
    put16(&mut block, 16, 12);
    put32(&mut block, 24, LOST_AND_FOUND);
    put16(&mut block, 28, BLOCK as u16 - 24);
    block[30] = name.len() as u8;
    block[31] = 2;
    block[32..][..name.len()].copy_from_slice(name);
    disk.write(root, &block)?;

    block.fill(0);
    first_block(&mut block, LOST_AND_FOUND, ROOT);
    disk.write(lost, &block)?;
    for i in 1..LOST_BLOCKS {
        // No names yet, but room for some.
        block.fill(0);
        put16(&mut block, 4, BLOCK as u16);
        disk.write(lost + i, &block)?;
    }
    Ok(())
}
