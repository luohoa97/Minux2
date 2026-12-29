//! Four-level page tables.

use core::{arch::asm, ops::Range};
use kcore::frame::{FRAME_SIZE, Frame, FrameAllocator};

const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
const USER: u64 = 1 << 2;
const UNCACHED: u64 = 1 << 3 | 1 << 4;
const NO_EXECUTE: u64 = 1 << 63;
const ADDRESS: u64 = 0x000f_ffff_ffff_f000;

const ENTRIES: usize = 512;

/// Pages below this belong to programs, and pages above to the kernel.
const USER_END: u64 = 1 << 47;

/// What code may do with a page. No variant is both writable and executable.
#[derive(Clone, Copy, Debug)]
pub enum Access {
    Read,
    ReadWrite,
    Execute,
    /// Uncached read and write, for device registers.
    Device,
}

impl Access {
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
    /// The address isn't page-aligned, or the CPU can't use it.
    BadAddress,
    AlreadyMapped,
    OutOfFrames,
}

type Table = [u64; ENTRIES];

/// Where all RAM appears in the kernel's address space.
#[derive(Clone, Copy)]
pub struct DirectMap {
    offset: u64,
}

impl DirectMap {
    /// # Safety
    /// Every frame the allocator hands out must be mapped, readable and
    /// writable, at its physical address plus `offset`, in the active page
    /// tables and in any table later made active.
    pub const unsafe fn new(offset: u64) -> Self {
        Self { offset }
    }

    pub const fn address(self, physical: u64) -> u64 {
        self.offset + physical
    }

    pub const fn pointer<T>(self, frame: Frame) -> *mut T {
        self.address(frame.address()) as *mut T
    }
}

/// One set of page tables. The lower half belongs to a program. The upper half
/// is the kernel's, and is the same in every address space.
pub struct AddressSpace {
    root: Frame,
    memory: DirectMap,
    /// Whether other address spaces share this one's kernel half. New top-level
    /// entries there would be missing from the others.
    shared: bool,
}

impl AddressSpace {
    /// An address space with nothing mapped.
    pub fn new(frames: &mut FrameAllocator, memory: DirectMap) -> Result<Self, MapError> {
        let root = new_table(frames, memory)?;
        Ok(Self {
            root,
            memory,
            shared: false,
        })
    }

    /// An address space for a program. It has the same kernel half as this one
    /// and an empty user half.
    pub fn new_user(&mut self, frames: &mut FrameAllocator) -> Result<Self, MapError> {
        let space = Self::new(frames, self.memory)?;
        self.shared = true;
        for index in ENTRIES / 2..ENTRIES {
            let entry = |root| self.memory.pointer::<u64>(root).wrapping_add(index);
            // SAFETY: both roots are live tables, and the new one isn't in use.
            unsafe { entry(space.root).write_volatile(entry(self.root).read_volatile()) };
        }
        Ok(space)
    }

    /// Frees the user half: every table and every frame mapped there.
    ///
    /// # Safety
    /// The address space must not be active, and its user frames must not be
    /// used anywhere else.
    pub unsafe fn destroy_user(self, frames: &mut FrameAllocator) {
        let end = ENTRIES / 2;
        // SAFETY: the caller guarantees that nothing uses the user half.
        unsafe { self.free_entries(frames, self.root, 0..end, 3) };
        frames.free(self.root).expect("the root was allocated");
    }

    /// Frees what a range of entries points to, and everything below that.
    ///
    /// # Safety
    /// As for [`Self::destroy_user`].
    unsafe fn free_entries(
        &self,
        frames: &mut FrameAllocator,
        table: Frame,
        range: Range<usize>,
        level: u32,
    ) {
        for index in range {
            // SAFETY: `table` is a live table of this address space.
            let value = unsafe {
                self.memory
                    .pointer::<u64>(table)
                    .wrapping_add(index)
                    .read_volatile()
            };
            if value & PRESENT == 0 {
                continue;
            }
            let frame = Frame::containing(value & ADDRESS);
            if level > 0 {
                // SAFETY: as for this function.
                unsafe { self.free_entries(frames, frame, 0..ENTRIES, level - 1) };
            }
            frames.free(frame).expect("the frame was allocated");
        }
    }

    /// Maps one page to a frame. Programs can use it if it's in the user half.
    ///
    /// # Safety
    /// The new mapping must not break memory safety, for example by making
    /// memory that Rust code treats as immutable writable elsewhere.
    pub unsafe fn map(
        &mut self,
        frames: &mut FrameAllocator,
        page: u64,
        frame: Frame,
        access: Access,
    ) -> Result<(), MapError> {
        if !page.is_multiple_of(FRAME_SIZE) || !is_canonical(page) {
            return Err(MapError::BadAddress);
        }
        let user = if page < USER_END { USER } else { 0 };
        let mut table = self.root;
        for level in [3, 2, 1] {
            let entry = self.entry(table, page, level);
            // SAFETY: `entry` returns a pointer into a table this owns.
            let value = unsafe { entry.read_volatile() };
            table = if value & PRESENT != 0 {
                Frame::containing(value & ADDRESS)
            } else {
                assert!(
                    level != 3 || user != 0 || !self.shared,
                    "other address spaces would miss this kernel mapping"
                );
                let new = new_table(frames, self.memory)?;
                // The last level sets the real permissions.
                // SAFETY: as above.
                unsafe { entry.write_volatile(new.address() | PRESENT | WRITABLE | user) };
                new
            };
        }
        let entry = self.entry(table, page, 0);
        // SAFETY: as above. The caller vouches for the mapping itself. The CPU
        // doesn't cache missing entries, so there is nothing to flush.
        unsafe {
            if entry.read_volatile() & PRESENT != 0 {
                return Err(MapError::AlreadyMapped);
            }
            entry.write_volatile(frame.address() | access.bits() | user);
        }
        Ok(())
    }

    /// Removes one page and returns the frame it pointed to. Page tables that
    /// become empty are kept.
    ///
    /// # Safety
    /// Nothing may use the page afterwards.
    pub unsafe fn unmap(&mut self, page: u64) -> Option<Frame> {
        let entry = self.last_entry(page)?;
        // SAFETY: the entry is in a table this owns, and the caller no longer
        // uses the page. `invlpg` drops the CPU's cached copy of the entry.
        unsafe {
            let value = entry.read_volatile();
            entry.write_volatile(0);
            asm!("invlpg [{}]", in(reg) page, options(nostack, preserves_flags));
            Some(Frame::containing(value & ADDRESS))
        }
    }

    /// Where a program's readable memory is in physical memory. Returns nothing
    /// for an address the program can't read itself.
    pub fn user_address(&self, address: u64) -> Option<u64> {
        if address >= USER_END {
            return None;
        }
        // SAFETY: the entry is in a table this owns.
        let value = unsafe { self.last_entry(address)?.read_volatile() };
        Some((value & ADDRESS) + address % FRAME_SIZE)
    }

    /// The last-level entry of a mapped address.
    fn last_entry(&self, address: u64) -> Option<*mut u64> {
        let mut table = self.root;
        for level in [3, 2, 1] {
            // SAFETY: `entry` returns a pointer into a table this owns.
            let value = unsafe { self.entry(table, address, level).read_volatile() };
            if value & PRESENT == 0 {
                return None;
            }
            table = Frame::containing(value & ADDRESS);
        }
        let entry = self.entry(table, address, 0);
        // SAFETY: as above.
        let present = unsafe { entry.read_volatile() } & PRESENT != 0;
        present.then_some(entry)
    }

    /// The physical address of the top-level table.
    pub fn root(&self) -> u64 {
        self.root.address()
    }

    /// Makes the CPU use this address space.
    ///
    /// # Safety
    /// It must map everything the kernel is using, at the same addresses:
    /// its code, data and current stack, and the direct map.
    pub unsafe fn activate(&self) {
        // SAFETY: the caller guarantees that execution can continue.
        unsafe {
            activate(self.root());
        }
    }

    /// The entry for `page` in a table. Level 3 is the root, level 0 the last.
    fn entry(&self, table: Frame, page: u64, level: u32) -> *mut u64 {
        let index = (page >> (12 + 9 * level)) as usize % ENTRIES;
        self.memory.pointer::<u64>(table).wrapping_add(index)
    }
}

/// Makes the CPU use the page tables at a physical address.
///
/// # Safety
/// As for [`AddressSpace::activate`].
pub unsafe fn activate(root: u64) {
    // SAFETY: the caller guarantees that execution can continue.
    unsafe { asm!("mov cr3, {}", in(reg) root, options(nostack, preserves_flags)) };
}

fn new_table(frames: &mut FrameAllocator, memory: DirectMap) -> Result<Frame, MapError> {
    let frame = frames.allocate().ok_or(MapError::OutOfFrames)?;
    // SAFETY: the frame was free, so nothing else uses it, and the direct map
    // covers it.
    unsafe { memory.pointer::<Table>(frame).write([0; ENTRIES]) };
    Ok(frame)
}

/// Bits 47 to 63 of a usable address are all equal.
const fn is_canonical(address: u64) -> bool {
    let high = address >> 47;
    high == 0 || high == 0x1_ffff
}

/// The frame numbers that lie entirely inside a physical range.
pub fn whole_frames(range: Range<u64>) -> Range<usize> {
    range.start.div_ceil(FRAME_SIZE) as usize..(range.end / FRAME_SIZE) as usize
}
