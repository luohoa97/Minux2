//! Which blocks and inodes are taken.

use crate::{
    BITS, Disk, Ext2, INODES_START, Problem, Result, Room, cache::Kind, get16, get32, put16,
};

/// Where the parts of a group of blocks are.
#[derive(Clone, Copy)]
pub struct Group {
    pub block_map: u32,
    pub inode_map: u32,
    pub inodes: u32,
}

/// The block after the superblock has 32 bytes about each group.
pub(crate) const GROUPS: u32 = 1;
const FREE_BLOCKS: usize = 12;
const FREE_INODES: usize = 14;
const DIRECTORIES: usize = 16;

/// The first inode that isn't special, as the format always had it.
const FIRST_NORMAL: u32 = 11;

impl<D: Disk> Ext2<'_, D> {
    pub(crate) fn group(&mut self, i: u32) -> Result<Group> {
        let raw = &self.cache.read(GROUPS)?[32 * i as usize..];
        let group = Group {
            block_map: get32(raw, 0),
            inode_map: get32(raw, 4),
            inodes: get32(raw, 8),
        };
        for block in [group.block_map, group.inode_map, group.inodes] {
            if self.pointer(block)? <= GROUPS {
                return Err(Problem::Damaged);
            }
        }
        Ok(group)
    }

    /// Adds to one of the counters of a group.
    fn count(&mut self, group: u32, counter: usize, change: i16) -> Result<()> {
        let at = 32 * group as usize + counter;
        let groups = self.cache.change(GROUPS, Kind::Map)?;
        let value = get16(groups, at).saturating_add_signed(change);
        put16(groups, at, value);
        Ok(())
    }

    /// How many blocks are free. Those of files that are gone count after the next
    /// [`Self::commit`].
    pub fn free_blocks(&mut self) -> Result<u32> {
        Ok(self.count_free()?.0)
    }

    /// Free blocks and inodes, as the groups count them.
    pub fn count_free(&mut self) -> Result<(u32, u32)> {
        let groups = self.cache.read(GROUPS)?;
        let sum = |counter| {
            let each = (0..self.groups as usize).map(|i| get16(groups, 32 * i + counter));
            each.map(u32::from).sum()
        };
        Ok((sum(FREE_BLOCKS), sum(FREE_INODES)))
    }

    /// Takes the first free bit of a map from `start` on.
    fn take(&mut self, map: u32, start: u32, end: u32) -> Result<Option<u32>> {
        let bits = self.cache.read(map)?;
        let is_free = |bit: &u32| bits[(bit / 8) as usize] & 1 << (bit % 8) == 0;
        let mut at = start;
        while at < end {
            if at.is_multiple_of(8) && bits[(at / 8) as usize] == 0xff {
                at += 8;
            } else if is_free(&at) {
                self.cache.change(map, Kind::Map)?[(at / 8) as usize] |= 1 << (at % 8);
                return Ok(Some(at));
            } else {
                at += 1;
            }
        }
        Ok(None)
    }

    fn give_back(&mut self, map: u32, bit: u32) -> Result<()> {
        assert!(bit < BITS);
        let byte = &mut self.cache.change(map, Kind::Map)?[(bit / 8) as usize];
        if *byte & 1 << (bit % 8) == 0 {
            return Err(Problem::Damaged);
        }
        *byte &= !(1 << (bit % 8));
        Ok(())
    }

    pub(crate) fn allocate_block(&mut self) -> Result<u32> {
        let size = self.blocks_per_group;
        // Once more at the end for what is before `look_at` in its group.
        for i in 0..=self.groups {
            let group = (self.look_at / size + i) % self.groups;
            let first = group * size;
            let mut start = if i == 0 { self.look_at % size } else { 0 };
            let end = size.min(self.blocks - first);
            let map = self.group(group)?.block_map;
            while let Some(bit) = self.take(map, start, end)? {
                let block = first + bit;
                if let Room::NoneBefore(next) = self.cache.disk.prepare(block)? {
                    self.give_back(map, bit)?;
                    start = next.saturating_sub(first).max(bit + 1);
                    continue;
                }
                self.count(group, FREE_BLOCKS, -1)?;
                self.look_at = (block + 1) % self.blocks;
                return Ok(block);
            }
        }
        Err(Problem::Full)
    }

    pub(crate) fn free_block(&mut self, block: u32) -> Result<()> {
        let group = block / self.blocks_per_group;
        let map = self.group(group)?.block_map;
        self.give_back(map, block % self.blocks_per_group)?;
        self.count(group, FREE_BLOCKS, 1)?;
        self.look_at = self.look_at.min(block);
        self.cache.drop_changes(block)?;
        self.freed = true;
        Ok(())
    }

    pub(crate) fn allocate_inode(&mut self, is_directory: bool) -> Result<u32> {
        for group in 0..self.groups {
            let first = group * self.inodes_per_group + INODES_START;
            let start = (FIRST_NORMAL + 1).saturating_sub(first);
            let map = self.group(group)?.inode_map;
            if let Some(bit) = self.take(map, start, self.inodes_per_group)? {
                self.count(group, FREE_INODES, -1)?;
                self.count(group, DIRECTORIES, is_directory.into())?;
                return Ok(first + bit);
            }
        }
        Err(Problem::Full)
    }

    pub(crate) fn free_inode(&mut self, number: u32, was_directory: bool) -> Result<()> {
        let i = number - INODES_START;
        let group = i / self.inodes_per_group;
        let map = self.group(group)?.inode_map;
        self.give_back(map, i % self.inodes_per_group)?;
        self.count(group, FREE_INODES, 1)?;
        self.count(group, DIRECTORIES, -i16::from(was_directory))
    }
}
