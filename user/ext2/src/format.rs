//! Makes new, empty disks.

use crate::{
    BITS, BLOCK, Block, Broken, CLEAN, DIRECTORY_MODE, Disk, FEWER_COPIES, FILE_TYPES,
    INODES_START, LARGE_FILES, MAGIC, MAX_GROUPS, ROOT, SECTORS, SUPER, directory::first_block,
    put16, put32,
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
}

const INODE_SIZE: usize = 256;
const INODES_PER_GROUP: u32 = 8192;
const TABLE: u32 = INODES_PER_GROUP * INODE_SIZE as u32 / BLOCK as u32;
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

struct Layout {
    first: u32,
    /// How many blocks there are.
    size: u32,
    /// How many are taken by what each group has.
    taken: u32,
}

impl Layout {
    fn new(group: u32, blocks: u32) -> Self {
        let first = group * BITS;
        Self {
            first,
            size: BITS.min(blocks - first),
            taken: u32::from(has_copy(group)) * 2 + 2 + TABLE,
        }
    }

    fn block_map(&self) -> u32 {
        self.first + self.taken - TABLE - 2
    }
}

/// How much of a disk gets used.
fn usable(blocks: u32) -> u32 {
    // A small rest isn't worth the tables it would need.
    match blocks % BITS {
        rest @ ..1024 => blocks - rest,
        _ => blocks,
    }
}

/// The blocks that are taken on a disk of that size from the start. [`format()`] only writes
/// some of them, and needs zeros in the others.
pub fn tables(blocks: u32) -> impl Iterator<Item = Range<u32>> {
    let blocks = usable(blocks);
    (0..blocks.div_ceil(BITS)).map(move |group| {
        let layout = Layout::new(group, blocks);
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

    let mut table = [0; BLOCK];
    let mut free_blocks = 0;
    for group in 0..groups {
        let layout = Layout::new(group, blocks);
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
        set_bits(&mut map, INODES_PER_GROUP, BITS);
        disk.write(layout.block_map() + 1, &map)?;

        let raw = &mut table[32 * group as usize..];
        put32(raw, 0, layout.block_map());
        put32(raw, 4, layout.block_map() + 1);
        put32(raw, 8, layout.block_map() + 2);
        put16(raw, 12, (layout.size - used_blocks) as u16);
        put16(raw, 14, (INODES_PER_GROUP - used_inodes) as u16);
        put16(raw, 16, directories);
        free_blocks += layout.size - used_blocks;
    }
    first_directories(disk, &Layout::new(0, blocks), label.time)?;

    let mut first = [0; BLOCK];
    let sb = &mut first[SUPER..];
    put32(sb, 0, groups * INODES_PER_GROUP);
    put32(sb, 4, blocks);
    put32(sb, 12, free_blocks);
    put32(sb, 16, groups * INODES_PER_GROUP - LOST_AND_FOUND);
    put32(sb, 24, 2); // 1024 << 2 is the size of a block
    put32(sb, 28, 2);
    put32(sb, 32, BITS);
    put32(sb, 36, BITS);
    put32(sb, 40, INODES_PER_GROUP);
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

    for group in (1..groups).filter(|group| has_copy(*group)) {
        // The copies start at the start of their block, and say where they are.
        let mut copy = [0; BLOCK];
        copy[..1024].copy_from_slice(&first[SUPER..2 * SUPER]);
        put16(&mut copy, 90, group as u16);
        disk.write(group * BITS, &copy)?;
        disk.write(group * BITS + 1, &table)?;
    }
    disk.write(1, &table)?;
    // Last, so that an unfinished one doesn't look like a file system.
    disk.write(0, &first)?;
    disk.flush()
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
