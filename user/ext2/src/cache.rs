//! Keeps blocks in memory, and decides in which order changes reach the disk.

use crate::{BLOCK, Block, Broken, Disk};

/// What a changed block is for. The order of these matters: each only points to the
/// ones before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// Which blocks and inodes are taken. It isn't 0, so that a new [`Slot`] is all
    /// zeros, and takes no room in a program file.
    Map = 1,
    Data,
    /// Pointers to more blocks.
    Index,
    Inode,
    Directory,
}

const KINDS: [Kind; 5] = [
    Kind::Map,
    Kind::Data,
    Kind::Index,
    Kind::Inode,
    Kind::Directory,
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// For new things: first the thing, then what points to it.
    Grow,
    /// For things that go away: the other way around.
    Shrink,
}

/// Room for one block.
#[derive(Clone, Copy)]
pub struct Slot {
    /// 0 if it's empty, and otherwise one more than the block's number.
    block: u32,
    /// When it was last used.
    used: u64,
    /// Whether the disk doesn't have this yet, and why.
    changed: Option<Kind>,
    data: Block,
}

impl Slot {
    pub const EMPTY: Self = Self {
        block: 0,
        used: 0,
        changed: None,
        data: [0; BLOCK],
    };
}

pub struct Cache<'a, D> {
    disk: D,
    slots: &'a mut [Slot],
    uses: u64,
}

impl<'a, D: Disk> Cache<'a, D> {
    pub fn new(disk: D, slots: &'a mut [Slot]) -> Self {
        Self {
            disk,
            slots,
            uses: 0,
        }
    }

    /// The slot with a block. If it's a new one, says so, and its data is wrong.
    fn slot(&mut self, block: u32) -> Result<(&mut Slot, &mut D, bool), Broken> {
        self.uses += 1;
        let tag = block + 1;
        let found = self.slots.iter().position(|slot| slot.block == tag);
        let i = match found {
            Some(i) => i,
            None => {
                let unchanged = self.slots.iter().enumerate();
                let unchanged = unchanged.filter(|(_, slot)| slot.changed.is_none());
                let oldest = unchanged.min_by_key(|(_, slot)| slot.used);
                // No change is that large.
                oldest.ok_or(Broken)?.0
            }
        };
        let slot = &mut self.slots[i];
        slot.used = self.uses;
        slot.block = tag;
        Ok((slot, &mut self.disk, found.is_none()))
    }

    fn load(&mut self, block: u32) -> Result<&mut Slot, Broken> {
        let (slot, disk, new) = self.slot(block)?;
        if new {
            // In case that fails.
            slot.block = 0;
            disk.read(block, &mut slot.data)?;
            slot.block = block + 1;
        }
        Ok(slot)
    }

    pub fn read(&mut self, block: u32) -> Result<&Block, Broken> {
        Ok(&self.load(block)?.data)
    }

    /// A block to change. It reaches the disk with [`Self::commit`].
    pub fn change(&mut self, block: u32, kind: Kind) -> Result<&mut Block, Broken> {
        let slot = self.load(block)?;
        // One that is new stays so, whatever else happens to it.
        slot.changed = Some(slot.changed.map_or(kind, |before| before.min(kind)));
        Ok(&mut slot.data)
    }

    /// Fills a block with zeros, whatever is on the disk.
    pub fn fill_new(&mut self, block: u32, kind: Kind) -> Result<&mut Block, Broken> {
        let (slot, ..) = self.slot(block)?;
        slot.data.fill(0);
        slot.changed = Some(kind);
        Ok(&mut slot.data)
    }

    /// Writes one block without waiting for the others.
    pub fn write_now(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        self.load(block)?.data = *data;
        self.disk.write(block, data)
    }

    pub fn commit(&mut self, order: Order) -> Result<(), Broken> {
        for i in 0..KINDS.len() {
            let kind = match order {
                Order::Grow => KINDS[i],
                Order::Shrink => KINDS[KINDS.len() - 1 - i],
            };
            for slot in self.slots.iter_mut() {
                if slot.changed == Some(kind) {
                    self.disk.write(slot.block - 1, &slot.data)?;
                    slot.changed = None;
                }
            }
        }
        Ok(())
    }

    /// Goes back to what is on the disk.
    pub fn forget_changes(&mut self) {
        for slot in self.slots.iter_mut() {
            if slot.changed.take().is_some() {
                slot.block = 0;
            }
        }
    }

    pub fn flush(&mut self) -> Result<(), Broken> {
        self.disk.flush()
    }
}
