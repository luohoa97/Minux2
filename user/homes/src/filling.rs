//! Puts files into a new home before anyone uses it, for a user who had one that isn't encrypted.

use crate::{Container, Problem, SLOTS_TO_FILL, Storage, why};
use alloc::vec::Vec;
use ext2::{Ext2, ROOT, Slot};

/// How much to write at once, at most.
pub const AT_ONCE: usize = 64 << 10;

/// A home that gets its files. Those are known by numbers, and [`Filling::TOP`] is the home
/// itself.
pub struct Filling<'a, S>(Ext2<'a, Container<S>>);

impl<'a, S: Storage> Filling<'a, S> {
    pub const TOP: u32 = ROOT;

    /// What [`new`](Self::new) needs to remember parts of the disk.
    pub fn slots() -> Result<Vec<Slot>, Problem> {
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(SLOTS_TO_FILL)
            .map_err(|_| Problem::NoMemory)?;
        slots.resize(SLOTS_TO_FILL, Slot::EMPTY);
        Ok(slots)
    }

    /// The slots must be new. `time` is in seconds since 1970, and all files get it.
    pub fn new(home: Container<S>, slots: &'a mut [Slot], time: u32) -> Result<Self, Problem> {
        let blocks = home.blocks();
        let mut files = Ext2::open(home, blocks, slots).map_err(why)?;
        files.set_start_time(time);
        Ok(Self(files))
    }

    /// Makes an empty file or directory, and returns its number. The name must be new.
    pub fn add(
        &mut self,
        directory: u32,
        name: &[u8],
        is_directory: bool,
        mode: u16,
    ) -> Result<u32, Problem> {
        let number = self.0.create(directory, name, is_directory, 0);
        let number = number.map_err(why)?;
        self.0.set_mode(number, mode, 0).map_err(why)?;
        Ok(number)
    }

    /// Writes a part of a file, at most [`AT_ONCE`].
    pub fn write(&mut self, file: u32, at: u64, data: &[u8]) -> Result<(), Problem> {
        let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&data[at..][..to.len()]);
        match self.0.write(file, at, data.len(), 0, copy).map_err(why)? {
            count if count == data.len() => Ok(()),
            _ => Err(Problem::Full),
        }
    }

    /// Adds zeros at the end of a file, which take no room.
    pub fn resize(&mut self, file: u32, size: u64) -> Result<(), Problem> {
        self.0.resize(file, size, 0).map_err(why)
    }

    /// The number of what has this name.
    pub fn find(&mut self, directory: u32, name: &[u8]) -> Result<u32, Problem> {
        let found = self.0.find(directory, name).map_err(why)?;
        found.ok_or(Problem::Damaged)
    }

    pub fn size(&mut self, file: u32) -> Result<u64, Problem> {
        Ok(self.0.inode(file).map_err(why)?.size())
    }

    /// Whether a part of a file is like that.
    pub fn is(&mut self, file: u32, at: u64, data: &[u8]) -> Result<bool, Problem> {
        let mut is_same = true;
        let compare = |at: usize, from: &[u8]| is_same &= data[at..][..from.len()] == *from;
        let length = self.0.read(file, at, data.len(), compare).map_err(why)?;
        Ok(is_same && length == data.len())
    }

    /// Makes sure that everything stays, even without power.
    pub fn save(&mut self) -> Result<(), Problem> {
        self.0.settle(0).map_err(why)
    }
}
