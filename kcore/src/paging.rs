//! Four-level page tables: what the entries mean, and who may change them how.
//!
//! This only sees tables through [`Entries`], which the kernel implements with real
//! memory. What programs can do to their address spaces is in [`crate::space`], which
//! also has the proofs.

use crate::frame::{FRAME_SIZE, Frame};
use core::ops::Range;

pub(crate) const PRESENT: u64 = 1 << 0;
pub(crate) const WRITABLE: u64 = 1 << 1;
pub(crate) const USER: u64 = 1 << 2;
const UNCACHED: u64 = 1 << 3 | 1 << 4;
/// Entry 5 of the page attribute table, which Limine sets up. The CPU may
/// combine writes, which is fast and fine for pixels.
const WRITE_COMBINING: u64 = 1 << 3 | 1 << 7;
/// The CPU ignores this bit. It marks memory that no object is made of, so nothing
/// counts its uses. The direct map may not cover it.
pub(crate) const NO_OBJECT: u64 = 1 << 9;
/// The CPU ignores this one too. The program had the right to write to the frame when it
/// mapped it, whatever it may do with the page now.
pub(crate) const MAY_WRITE: u64 = 1 << 10;
pub(crate) const NO_EXECUTE: u64 = 1 << 63;
pub(crate) const ADDRESS: u64 = 0x000f_ffff_ffff_f000;

/// How many entries a table has.
pub const ENTRIES: usize = 512;

/// The entries of the top-level table that belong to the program. The kernel has the rest.
pub(crate) const USER_ENTRIES: usize = ENTRIES / 2;

/// Pages below this belong to programs, and pages above to the kernel.
pub(crate) const USER_END: u64 = 1 << 47;

/// Where programs can map memory. The first page stays free to catch null
/// pointers. The last one does because a `syscall` at its end would return to
/// an address the CPU can't use.
const USER_PAGES: Range<u64> = FRAME_SIZE..USER_END - FRAME_SIZE;

/// What a program may do with a page of its memory. No variant is both writable and
/// executable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Access {
    /// The page keeps its frame, but the program can't use it now.
    None,
    Read,
    ReadWrite,
    Execute,
}

impl Access {
    pub(crate) const fn bits(self) -> u64 {
        PRESENT
            | match self {
                // Without the user bit, only the kernel could use a page, and it never
                // uses those of programs.
                Self::None => NO_EXECUTE,
                Self::Read => USER | NO_EXECUTE,
                Self::ReadWrite => USER | WRITABLE | NO_EXECUTE,
                Self::Execute => USER,
            }
    }
}

/// What programs can map that no object is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum Foreign {
    /// Device registers: uncached, to read and write.
    Registers,
    /// Pixels, to read and write.
    Screen,
    /// Files loaded with the kernel, and tables of the firmware. Only to read.
    File,
}

impl Foreign {
    pub(crate) const fn bits(self) -> u64 {
        PRESENT
            | USER
            | NO_OBJECT
            | NO_EXECUTE
            | match self {
                Self::Registers => WRITABLE | UNCACHED,
                Self::Screen => WRITABLE | WRITE_COMBINING,
                Self::File => 0,
            }
    }
}

/// What the kernel may do with a page of its own. Programs can never use those.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub enum KernelAccess {
    Read,
    ReadWrite,
    Execute,
    /// Uncached read and write, for device registers.
    Device,
}

impl KernelAccess {
    const fn bits(self) -> u64 {
        PRESENT
            | match self {
                Self::Read => NO_EXECUTE,
                Self::ReadWrite => WRITABLE | NO_EXECUTE,
                Self::Execute => 0,
                Self::Device => WRITABLE | UNCACHED | NO_EXECUTE,
            }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum MapError {
    /// The address isn't page-aligned, or nothing can be mapped there, or the frame
    /// can't be mapped like this.
    BadAddress,
    AlreadyMapped,
    /// A page table is missing.
    NoTable,
    OutOfFrames,
}

/// The memory that page tables are in. The CPU reads it too, and sets bits for pages that
/// were used.
pub trait Entries {
    /// `index` is less than [`ENTRIES`].
    fn read(&self, table: Frame, index: usize) -> u64;
    fn write(&mut self, table: Frame, index: usize, value: u64);
}

/// Where an entry is: its table, and its number in there.
type Place = (Frame, usize);

/// One set of page tables. The lower half belongs to a program. The upper half
/// is the kernel's, and is the same in every address space.
///
/// Only [`crate::space`] changes the lower half.
pub struct AddressSpace<M> {
    root: Frame,
    memory: M,
}

impl<M: Entries> AddressSpace<M> {
    /// The address space whose top-level table is `root`.
    pub const fn new(root: Frame, memory: M) -> Self {
        Self { root, memory }
    }

    /// The top-level table.
    pub const fn root(&self) -> Frame {
        self.root
    }

    /// Maps one of the kernel's own pages.
    pub fn map_kernel(
        &mut self,
        page: u64,
        frame: Frame,
        access: KernelAccess,
    ) -> Result<(), MapError> {
        if !is_kernel_page(page) {
            return Err(MapError::BadAddress);
        }
        self.fill(page, frame.address() & ADDRESS | access.bits())
    }

    /// Adds the next page table that one of the kernel's own pages needs. It must be all
    /// zeros.
    pub fn add_kernel_table(&mut self, page: u64, table: Frame) -> Result<(), MapError> {
        if !is_kernel_page(page) {
            return Err(MapError::BadAddress);
        }
        self.link(page, table.address() & ADDRESS | PRESENT | WRITABLE)
    }

    /// Unmaps one of the kernel's own pages and returns its frame. Page tables that become
    /// empty are kept. The caller must flush what CPUs know about the page.
    pub fn unmap_kernel(&mut self, page: u64) -> Option<Frame> {
        if !is_kernel_page(page) {
            return None;
        }
        self.take(page).map(|(frame, _)| frame)
    }

    /// Gives a new address space the same kernel half as this one. The kernel half must not
    /// get new top-level entries afterwards, because they would be missing there.
    pub fn share_kernel_half(&mut self, with: Frame) {
        for index in USER_ENTRIES..ENTRIES {
            let entry = self.memory.read(self.root, index);
            self.memory.write(with, index, entry);
        }
    }

    /// Maps a page of a program. `may_write` says whether it could ever write there.
    pub(crate) fn map(
        &mut self,
        page: u64,
        frame: Frame,
        access: Access,
        may_write: bool,
    ) -> Result<(), MapError> {
        let may_write = if may_write { MAY_WRITE } else { 0 };
        self.fill(page, frame.address() & ADDRESS | access.bits() | may_write)
    }

    /// Maps a page of a program to something that isn't an object.
    pub(crate) fn map_foreign(
        &mut self,
        page: u64,
        frame: Frame,
        what: Foreign,
    ) -> Result<(), MapError> {
        self.fill(page, frame.address() & ADDRESS | what.bits())
    }

    /// Adds the next page table that a program's page needs. It must be all zeros.
    pub(crate) fn add_table(&mut self, page: u64, table: Frame) -> Result<(), MapError> {
        // The last level sets the real permissions.
        self.link(page, table.address() & ADDRESS | PRESENT | WRITABLE | USER)
    }

    /// Whether a program's page can have this access. None if nothing is mapped there.
    pub fn allows(&self, page: u64, access: Access) -> Option<bool> {
        let (_, value) = self.last_entry(page)?;
        Some(allows(value, access))
    }

    /// What a program may do with a page now. None if nothing is mapped there.
    pub fn access(&self, page: u64) -> Option<Access> {
        let (_, value) = self.last_entry(page)?;
        Some(match value {
            _ if value & USER == 0 => Access::None,
            _ if value & WRITABLE != 0 => Access::ReadWrite,
            _ if value & NO_EXECUTE == 0 => Access::Execute,
            _ => Access::Read,
        })
    }

    /// Changes what a program may do with a page that is mapped. Returns whether that is
    /// allowed, and does nothing if it isn't, or if nothing is mapped there.
    pub(crate) fn protect(&mut self, page: u64, access: Access) -> Option<bool> {
        let ((table, index), value) = self.last_entry(page)?;
        if !allows(value, access) {
            return Some(false);
        }
        let kept = value & (ADDRESS | MAY_WRITE);
        self.memory.write(table, index, kept | access.bits());
        Some(true)
    }

    /// Moves a program's page to a free place. Returns whether that is allowed, as for
    /// [`Self::protect`].
    pub(crate) fn move_page(&mut self, from: u64, to: u64, access: Access) -> Option<bool> {
        let ((old_table, old_index), value) = self.last_entry(from)?;
        if !allows(value, access) || self.is_free(to).is_err() {
            return Some(false);
        }
        let (new_table, new_index) = self.find_entry(to).ok()?;
        // Only one entry has the frame afterwards, so the number of its users stays right.
        let kept = value & (ADDRESS | MAY_WRITE);
        self.memory.write(old_table, old_index, 0);
        self.memory
            .write(new_table, new_index, kept | access.bits());
        Some(true)
    }

    /// Whether a page could be mapped here right away.
    pub fn is_free(&self, page: u64) -> Result<(), MapError> {
        let (table, index) = self.find_entry(page).map_err(|_| MapError::NoTable)?;
        match self.memory.read(table, index) & PRESENT {
            0 => Ok(()),
            _ => Err(MapError::AlreadyMapped),
        }
    }

    /// Unmaps a page. Returns its frame, and whether that is an object. Page tables that
    /// become empty are kept.
    pub(crate) fn take(&mut self, page: u64) -> Option<(Frame, bool)> {
        let ((table, index), value) = self.last_entry(page)?;
        self.memory.write(table, index, 0);
        Some((target(value), value & NO_OBJECT == 0))
    }

    /// Where a program's readable memory is in physical memory. Returns nothing
    /// for an address the program can't read itself, or that isn't RAM.
    pub fn user_address(&self, address: u64) -> Option<u64> {
        if address >= USER_END {
            return None;
        }
        let (_, value) = self.last_entry(address)?;
        if value & NO_OBJECT != 0 || value & USER == 0 {
            return None;
        }
        Some((value & ADDRESS) + address % FRAME_SIZE)
    }

    /// Empties the user half. Calls `f` with every frame that was mapped there, except for
    /// those that no object is made of, and with every table, once that is empty.
    pub(crate) fn clear_user(&mut self, mut f: impl FnMut(&M, Frame)) {
        self.clear_entries(self.root, CLEARED_ENTRIES / 2, 3, &mut f);
    }

    /// Clears the first entries of a table, after everything below them.
    fn clear_entries(
        &mut self,
        table: Frame,
        count: usize,
        level: u32,
        f: &mut impl FnMut(&M, Frame),
    ) {
        for index in 0..count {
            let value = self.memory.read(table, index);
            if value & PRESENT == 0 {
                continue;
            }
            let frame = target(value);
            if level > 0 {
                self.clear_entries(frame, CLEARED_ENTRIES, level - 1, f);
            }
            self.memory.write(table, index, 0);
            // Tables never have this bit.
            if value & NO_OBJECT == 0 {
                f(&self.memory, frame);
            }
        }
    }

    /// Fills the last entry for a page, if it's empty. The CPU doesn't remember missing
    /// entries, so there is nothing to flush.
    fn fill(&mut self, page: u64, value: u64) -> Result<(), MapError> {
        let (table, index) = self.find_entry(page).map_err(|_| MapError::NoTable)?;
        if self.memory.read(table, index) & PRESENT != 0 {
            return Err(MapError::AlreadyMapped);
        }
        self.memory.write(table, index, value);
        Ok(())
    }

    /// Fills the entry where a page's first missing table should be.
    fn link(&mut self, page: u64, value: u64) -> Result<(), MapError> {
        let Err((table, index)) = self.find_entry(page) else {
            return Err(MapError::AlreadyMapped);
        };
        self.memory.write(table, index, value);
        Ok(())
    }

    /// What the last-level entry of a mapped address holds.
    #[cfg(kani)]
    pub(crate) fn entry_for_proof(&self, address: u64) -> Option<u64> {
        self.last_entry(address).map(|(_, value)| value)
    }

    /// The last-level entry of a mapped address, and what it holds.
    fn last_entry(&self, address: u64) -> Option<(Place, u64)> {
        let (table, index) = self.find_entry(address).ok()?;
        let value = self.memory.read(table, index);
        (value & PRESENT != 0).then_some(((table, index), value))
    }

    /// The last-level entry for an address, or else the empty entry above it
    /// where a table is missing.
    fn find_entry(&self, address: u64) -> Result<Place, Place> {
        let mut table = self.root;
        for level in [3, 2, 1] {
            let index = index(address, level);
            let value = self.memory.read(table, index);
            if value & PRESENT == 0 {
                return Err((table, index));
            }
            table = target(value);
        }
        Ok((table, index(address, 0)))
    }
}

/// How many entries of a table get cleared, and half as many of the top one. The proof can't look at
/// 512 of 512 of 512 tables, so it has smaller ones.
const CLEARED_ENTRIES: usize = if cfg!(kani) { 2 } else { ENTRIES };

/// Whether a page can have this access, by its entry.
const fn allows(value: u64, access: Access) -> bool {
    value & NO_OBJECT == 0 && (!matches!(access, Access::ReadWrite) || value & MAY_WRITE != 0)
}

/// The frame that an entry points to.
pub(crate) const fn target(value: u64) -> Frame {
    Frame::containing(value & ADDRESS)
}

/// The entry for an address in a table. Level 3 is the root, level 0 the last.
pub(crate) const fn index(address: u64, level: u32) -> usize {
    (address >> (12 + 9 * level)) as usize % ENTRIES
}

/// Whether programs can map memory there.
pub fn is_user_page(page: u64) -> bool {
    USER_PAGES.contains(&page) && page.is_multiple_of(FRAME_SIZE)
}

/// Whether an address is in the lower half, which belongs to programs.
pub const fn is_user_address(address: u64) -> bool {
    address < USER_END
}

/// Bits 47 to 63 of a usable address are all equal, and all set in the kernel's half.
const fn is_kernel_page(page: u64) -> bool {
    page >> 47 == 0x1_ffff && page.is_multiple_of(FRAME_SIZE)
}
