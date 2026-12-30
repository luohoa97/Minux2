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

/// In the order that is safe for new things.
pub const KINDS: [Kind; 5] = [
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
    before: Before,
    /// Whether it still has to go from the journal to its place.
    waits: bool,
    pub(crate) data: Block,
}

/// How to undo what the current operation did to a slot.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
enum Before {
    /// It did nothing. This is 0 for the same reason as in [`Kind`].
    Same = 0,
    /// The disk still has it.
    OnDisk,
    /// Another slot has a copy.
    Copied(u16),
    /// This one is such a copy, and has no block.
    IsCopy,
}

impl Slot {
    pub const EMPTY: Self = Self {
        block: 0,
        used: 0,
        changed: None,
        before: Before::Same,
        waits: false,
        data: [0; BLOCK],
    };

    fn is_for_journal(&self) -> bool {
        self.changed.is_some_and(|kind| kind != Kind::Data)
    }

    /// Whether another block can have the room.
    fn is_free(&self) -> bool {
        self.changed.is_none() && self.before == Before::Same
    }
}

pub struct Cache<'a, D> {
    pub(crate) disk: D,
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

    /// Keeps one slot for something else. Nothing may have changed yet.
    pub fn take_slot(&mut self) -> &'a mut Slot {
        let slots = core::mem::take(&mut self.slots);
        let (last, rest) = slots.split_last_mut().expect("there are many");
        self.slots = rest;
        last
    }

    fn find(&self, block: u32) -> Option<usize> {
        self.slots.iter().position(|slot| slot.block == block + 1)
    }

    fn oldest(&self) -> Result<usize, Broken> {
        let free = self.slots.iter().enumerate();
        let free = free.filter(|(_, slot)| slot.is_free());
        // No change is so large that there is none.
        let oldest = free.min_by_key(|(_, slot)| slot.used);
        Ok(oldest.ok_or(Broken)?.0)
    }

    /// The slot with a block. If it's a new one, says so, and its data is wrong.
    fn slot(&mut self, block: u32) -> Result<(usize, bool), Broken> {
        self.uses += 1;
        let found = self.find(block);
        let i = match found {
            Some(i) => i,
            None => self.oldest()?,
        };
        let slot = &mut self.slots[i];
        slot.used = self.uses;
        slot.block = block + 1;
        Ok((i, found.is_none()))
    }

    fn load(&mut self, block: u32) -> Result<usize, Broken> {
        let (i, new) = self.slot(block)?;
        if new {
            let slot = &mut self.slots[i];
            // In case that fails.
            slot.block = 0;
            self.disk.read(block, &mut slot.data)?;
            slot.block = block + 1;
        }
        Ok(i)
    }

    pub fn read(&mut self, block: u32) -> Result<&Block, Broken> {
        let i = self.load(block)?;
        Ok(&self.slots[i].data)
    }

    /// Makes sure that the current operation can be undone.
    fn prepare(&mut self, i: usize) -> Result<&mut Slot, Broken> {
        if self.slots[i].before == Before::Same {
            self.slots[i].before = match self.slots[i].changed {
                None => Before::OnDisk,
                Some(_) => {
                    let copy = self.oldest()?;
                    let Slot { changed, data, .. } = self.slots[i];
                    self.slots[copy] = Slot {
                        block: 0,
                        used: 0,
                        changed,
                        before: Before::IsCopy,
                        waits: false,
                        data,
                    };
                    Before::Copied(copy as u16)
                }
            };
        }
        Ok(&mut self.slots[i])
    }

    /// A block to change. It reaches the disk with [`Self::write_changes`], or through
    /// the journal.
    pub fn change(&mut self, block: u32, kind: Kind) -> Result<&mut Block, Broken> {
        let i = self.load(block)?;
        let slot = self.prepare(i)?;
        // One that is new stays so, whatever else happens to it.
        slot.changed = Some(slot.changed.map_or(kind, |before| before.min(kind)));
        Ok(&mut slot.data)
    }

    /// Fills a block with zeros, whatever is on the disk.
    pub fn fill_new(&mut self, block: u32, kind: Kind) -> Result<&mut Block, Broken> {
        let (i, _) = self.slot(block)?;
        let slot = self.prepare(i)?;
        slot.data.fill(0);
        slot.changed = Some(kind);
        Ok(&mut slot.data)
    }

    /// Writes one block without waiting for the others.
    pub fn write_now(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        let i = self.load(block)?;
        self.slots[i].data = *data;
        self.disk.write(block, data)
    }

    /// Says that nobody needs a block's contents any more.
    pub fn drop_changes(&mut self, block: u32) -> Result<(), Broken> {
        if let Some(i) = self.find(block)
            && self.slots[i].changed.is_some()
        {
            self.prepare(i)?.changed = None;
        }
        Ok(())
    }

    /// How many slots another operation could use.
    pub fn free_slots(&self) -> usize {
        self.slots.iter().filter(|slot| slot.is_free()).count()
    }

    pub fn changed_data(&self) -> usize {
        let is_data = |slot: &&Slot| slot.changed == Some(Kind::Data);
        self.slots.iter().filter(is_data).count()
    }

    pub fn has_changes(&self) -> bool {
        self.slots.iter().any(|slot| slot.changed.is_some())
    }

    /// Everything that changed and isn't data, with the number of the block.
    pub fn for_journal(&mut self) -> (&mut D, impl Iterator<Item = (u32, &mut Block)>) {
        let slots = self.slots.iter_mut();
        let changed = slots.filter(|slot| slot.is_for_journal());
        let blocks = changed.map(|slot| (slot.block - 1, &mut slot.data));
        (&mut self.disk, blocks)
    }

    pub fn write_data(&mut self) -> Result<(), Broken> {
        self.write_kind(Kind::Data)
    }

    /// The same for blocks that were free before the current operation. They won't be
    /// undone, because then nothing uses them.
    pub fn write_new_data(&mut self) -> Result<(), Broken> {
        self.write_data()?;
        for slot in self.slots.iter_mut() {
            if slot.changed.is_none() && slot.before == Before::OnDisk {
                slot.before = Before::Same;
            }
        }
        Ok(())
    }

    /// Everything is on the disk now.
    pub fn forget_changes(&mut self) {
        for slot in self.slots.iter_mut() {
            slot.changed = None;
        }
    }

    /// Writes everything that changed, in an order that is safe without a journal.
    pub fn write_changes(&mut self, order: Order) -> Result<(), Broken> {
        for i in 0..KINDS.len() {
            let kind = match order {
                Order::Grow => KINDS[i],
                Order::Shrink => KINDS[KINDS.len() - 1 - i],
            };
            self.write_kind(kind)?;
        }
        Ok(())
    }

    pub fn write_kind(&mut self, kind: Kind) -> Result<(), Broken> {
        self.write_some(
            |slot| slot.changed == Some(kind),
            |slot| slot.changed = None,
        )
    }

    /// Writes what the journal has to its places. It all stays marked as changed.
    pub fn write_back(&mut self) -> Result<(), Broken> {
        for slot in self.slots.iter_mut() {
            slot.waits = slot.is_for_journal();
        }
        self.write_some(|slot| slot.waits, |slot| slot.waits = false)
    }

    /// Writes all slots that are `wanted`, which they mustn't be any more after `finish`.
    fn write_some(
        &mut self,
        wanted: impl Fn(&Slot) -> bool,
        finish: impl Fn(&mut Slot),
    ) -> Result<(), Broken> {
        loop {
            let mut some = [0u16; 256];
            let mut count = 0;
            let slots = self.slots.iter().enumerate();
            for (i, _) in slots.filter(|(_, slot)| wanted(slot)).take(some.len()) {
                some[count] = i as u16;
                count += 1;
            }
            if count == 0 {
                return Ok(());
            }
            let some = &mut some[..count];
            some.sort_unstable_by_key(|i| self.slots[usize::from(*i)].block);
            let blocks = some.iter().map(|i| &self.slots[usize::from(*i)]);
            let mut blocks = blocks.map(|slot| (slot.block - 1, &slot.data));
            self.disk.write_many(&mut blocks)?;
            for i in some {
                finish(&mut self.slots[usize::from(*i)]);
            }
        }
    }

    /// Ends an operation that worked.
    pub fn keep(&mut self) {
        for slot in self.slots.iter_mut() {
            if core::mem::replace(&mut slot.before, Before::Same) == Before::IsCopy {
                slot.changed = None;
            }
        }
    }

    /// Goes back to how it was before the operation.
    pub fn undo(&mut self) {
        for i in 0..self.slots.len() {
            match self.slots[i].before {
                Before::OnDisk => {
                    self.slots[i].changed = None;
                    self.slots[i].block = 0;
                }
                Before::Copied(copy) => {
                    let Slot { changed, data, .. } = self.slots[copy as usize];
                    self.slots[i].changed = changed;
                    self.slots[i].data = data;
                }
                Before::Same | Before::IsCopy => {}
            }
        }
        self.keep();
    }

    /// Reads everything from the disk again.
    pub fn clear(&mut self) {
        for slot in self.slots.iter_mut() {
            slot.block = 0;
        }
    }

    pub fn flush(&mut self) -> Result<(), Broken> {
        self.disk.flush()
    }
}
