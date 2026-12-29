//! Four-level page tables.

use core::{arch::asm, ops::Range};
use kcore::frame::{FRAME_SIZE, Frame, FrameAllocator};

const PRESENT: u64 = 1 << 0;
const WRITABLE: u64 = 1 << 1;
const USER: u64 = 1 << 2;
const UNCACHED: u64 = 1 << 3 | 1 << 4;
/// Entry 5 of the page attribute table, which Limine sets up. The CPU may
/// combine writes, which is fast and fine for pixels.
const WRITE_COMBINING: u64 = 1 << 3 | 1 << 7;
/// The CPU ignores this bit. It marks memory that no object is made of, so nothing
/// counts its uses. The direct map may not cover it.
const NO_OBJECT: u64 = 1 << 9;
/// The CPU ignores this one too. The program had the right to write to the frame when it
/// mapped it, whatever it may do with the page now.
const MAY_WRITE: u64 = 1 << 10;
const NO_EXECUTE: u64 = 1 << 63;
const ADDRESS: u64 = 0x000f_ffff_ffff_f000;

const ENTRIES: usize = 512;

/// Pages below this belong to programs, and pages above to the kernel.
const USER_END: u64 = 1 << 47;

/// Where programs can map memory. The first page stays free to catch null
/// pointers. The last one does because a `syscall` at its end would return to
/// an address the CPU can't use.
const USER_PAGES: Range<u64> = FRAME_SIZE..USER_END - FRAME_SIZE;

/// What code may do with a page. No variant is both writable and executable.
#[derive(Clone, Copy, Debug)]
pub enum Access {
    Read,
    ReadWrite,
    Execute,
    /// For a program's page that it may not use now.
    None,
    /// Uncached read and write, for device registers.
    Device,
    /// The same, for programs.
    Registers,
    /// Pixels, for programs.
    Screen,
    /// Files loaded with the kernel, for programs.
    File,
}

impl Access {
    const fn bits(self) -> u64 {
        PRESENT
            | self.user_bit()
            | match self {
                Self::Read | Self::None => NO_EXECUTE,
                Self::ReadWrite => WRITABLE | NO_EXECUTE,
                Self::Execute => 0,
                Self::Device => WRITABLE | UNCACHED | NO_EXECUTE,
                Self::Registers => WRITABLE | UNCACHED | NO_OBJECT | NO_EXECUTE,
                Self::Screen => WRITABLE | WRITE_COMBINING | NO_OBJECT | NO_EXECUTE,
                Self::File => NO_OBJECT | NO_EXECUTE,
            }
    }

    /// Without this bit, only the kernel could use a page, and it never uses those of
    /// programs. So the page keeps its frame, and the program can't touch it.
    const fn user_bit(self) -> u64 {
        if matches!(self, Self::None) { 0 } else { USER }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum MapError {
    /// The address isn't page-aligned, or the CPU can't use it.
    BadAddress,
    AlreadyMapped,
    /// A page table is missing.
    NoTable,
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
}

impl AddressSpace {
    /// An address space with nothing mapped.
    pub fn new(frames: &mut FrameAllocator, memory: DirectMap) -> Result<Self, MapError> {
        let root = new_table(frames, memory)?;
        Ok(Self { root, memory })
    }

    /// The address space of a program, which lives in the frame `root`.
    ///
    /// # Safety
    /// The frame must hold what [`Self::prepare_user`] put there, and every
    /// change since then must have come from this type.
    pub unsafe fn user(root: Frame, memory: DirectMap) -> Self {
        Self { root, memory }
    }

    /// Makes a frame of zeros into an address space for a program, with the
    /// same kernel half as this one. The kernel half must not get new top-level
    /// entries afterwards, because they would be missing here.
    ///
    /// # Safety
    /// Nothing else may use the frame.
    pub unsafe fn prepare_user(&self, root: Frame) {
        for index in ENTRIES / 2..ENTRIES {
            let entry = |root| self.memory.pointer::<u64>(root).wrapping_add(index);
            // SAFETY: this space's root is a live table, and the caller vouches
            // for the new one.
            unsafe { entry(root).write_volatile(entry(self.root).read_volatile()) };
        }
    }

    /// Empties the user half. Calls `f` with every frame that was mapped there,
    /// except for those that no object is made of, and every table it needed.
    ///
    /// # Safety
    /// The address space must not be active.
    pub unsafe fn clear_user(&mut self, mut f: impl FnMut(Frame)) {
        // SAFETY: the caller guarantees that nothing uses the user half.
        unsafe { self.clear_entries(self.root, 0..ENTRIES / 2, 3, &mut f) };
    }

    /// Clears a range of entries, after everything below them.
    ///
    /// # Safety
    /// As for [`Self::clear_user`].
    unsafe fn clear_entries(
        &self,
        table: Frame,
        range: Range<usize>,
        level: u32,
        f: &mut impl FnMut(Frame),
    ) {
        for index in range {
            let entry = self.memory.pointer::<u64>(table).wrapping_add(index);
            // SAFETY: `table` is a live table of this address space.
            let value = unsafe { entry.read_volatile() };
            if value & PRESENT == 0 {
                continue;
            }
            let frame = Frame::containing(value & ADDRESS);
            // SAFETY: as for this function.
            unsafe {
                if level > 0 {
                    self.clear_entries(frame, 0..ENTRIES, level - 1, f);
                }
                entry.write_volatile(0);
            }
            // Tables never have this bit.
            if value & NO_OBJECT == 0 {
                f(frame);
            }
        }
    }

    /// Maps one kernel page to a frame, with new page tables where needed.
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
        loop {
            // SAFETY: the caller vouches for the mapping.
            match unsafe { self.map_with_tables(page, frame, access) } {
                Err(MapError::NoTable) => {
                    let table = new_table(frames, self.memory)?;
                    // SAFETY: the table is new and empty.
                    unsafe { self.add_table(page, table) }?;
                }
                result => return result,
            }
        }
    }

    /// Maps one page to a frame. Programs can use it if it's in the user half.
    ///
    /// # Safety
    /// As for [`Self::map`].
    pub unsafe fn map_with_tables(
        &mut self,
        page: u64,
        frame: Frame,
        access: Access,
    ) -> Result<(), MapError> {
        if !page.is_multiple_of(FRAME_SIZE) || !is_canonical(page) {
            return Err(MapError::BadAddress);
        }
        let entry = self.find_entry(page).map_err(|_| MapError::NoTable)?;
        // SAFETY: the entry is in a table this owns, and the caller vouches for
        // the mapping itself. The CPU doesn't cache missing entries, so there
        // is nothing to flush.
        unsafe {
            if entry.read_volatile() & PRESENT != 0 {
                return Err(MapError::AlreadyMapped);
            }
            entry.write_volatile(frame.address() | access.bits() & (!USER | user_bit(page)));
        }
        Ok(())
    }

    /// Remembers that a program may write to a page that was just mapped, if it wants to.
    pub fn allow_writing(&mut self, page: u64) {
        if let Some(entry) = self.last_entry(page) {
            // SAFETY: the entry is in a table this owns, and the CPU ignores the bit.
            unsafe { entry.write_volatile(entry.read_volatile() | MAY_WRITE) };
        }
    }

    /// Whether a program's page can have this access. None if nothing is mapped there.
    pub fn allows(&self, page: u64, access: Access) -> Option<bool> {
        // SAFETY: the entry is in a table this owns.
        let value = unsafe { self.last_entry(page)?.read_volatile() };
        let writes = matches!(access, Access::ReadWrite);
        Some(value & NO_OBJECT == 0 && (!writes || value & MAY_WRITE != 0))
    }

    /// Changes what a program may do with a page that is mapped. The caller must flush what
    /// CPUs know about it.
    ///
    /// # Safety
    /// [`Self::allows`] must have said yes.
    pub unsafe fn protect(&mut self, page: u64, access: Access) {
        let entry = self.last_entry(page).expect("the caller checked it");
        // SAFETY: the entry is in a table this owns, and the frame stays the same.
        unsafe {
            let kept = entry.read_volatile() & (ADDRESS | MAY_WRITE);
            entry.write_volatile(kept | access.bits());
        }
    }

    /// Moves a program's page. The caller must flush what CPUs know about the old one.
    ///
    /// # Safety
    /// [`Self::allows`] must have said yes for `from`, and `to` must be free.
    pub unsafe fn move_page(&mut self, from: u64, to: u64, access: Access) {
        let old = self.last_entry(from).expect("the caller checked it");
        let new = self.find_entry(to).expect("the caller checked it");
        // SAFETY: the entries are in tables this owns. Only one of them has the frame
        // afterwards, so the number of its users stays right.
        unsafe {
            let kept = old.read_volatile() & (ADDRESS | MAY_WRITE);
            old.write_volatile(0);
            new.write_volatile(kept | access.bits());
        }
    }

    /// Whether a page could be mapped here right away.
    pub fn is_free(&self, page: u64) -> Result<(), MapError> {
        let entry = self.find_entry(page).map_err(|_| MapError::NoTable)?;
        // SAFETY: the entry is in a table this owns.
        match unsafe { entry.read_volatile() } & PRESENT {
            0 => Ok(()),
            _ => Err(MapError::AlreadyMapped),
        }
    }

    /// Adds the next page table that a page needs.
    ///
    /// # Safety
    /// The frame must be all zeros, and nothing else may use it.
    pub unsafe fn add_table(&mut self, page: u64, table: Frame) -> Result<(), MapError> {
        if !is_canonical(page) {
            return Err(MapError::BadAddress);
        }
        let Err(missing) = self.find_entry(page) else {
            return Err(MapError::AlreadyMapped);
        };
        // The last level sets the real permissions.
        let value = table.address() | PRESENT | WRITABLE | user_bit(page);
        // SAFETY: the entry is in a table this owns, and is empty.
        unsafe { missing.write_volatile(value) };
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
    /// for an address the program can't read itself, or that isn't RAM.
    pub fn user_address(&self, address: u64) -> Option<u64> {
        if address >= USER_END {
            return None;
        }
        // SAFETY: the entry is in a table this owns.
        let value = unsafe { self.last_entry(address)?.read_volatile() };
        if value & NO_OBJECT != 0 || value & USER == 0 {
            return None;
        }
        Some((value & ADDRESS) + address % FRAME_SIZE)
    }

    /// Whether something is mapped there that isn't an object.
    pub fn is_foreign(&self, page: u64) -> bool {
        // SAFETY: the entry is in a table this owns.
        self.last_entry(page)
            .is_some_and(|entry| unsafe { entry.read_volatile() } & NO_OBJECT != 0)
    }

    /// The last-level entry of a mapped address.
    fn last_entry(&self, address: u64) -> Option<*mut u64> {
        let entry = self.find_entry(address).ok()?;
        // SAFETY: the entry is in a table this owns.
        let present = unsafe { entry.read_volatile() } & PRESENT != 0;
        present.then_some(entry)
    }

    /// The last-level entry for an address, or else the empty entry above it
    /// where a table is missing.
    fn find_entry(&self, address: u64) -> Result<*mut u64, *mut u64> {
        let mut table = self.root;
        for level in [3, 2, 1] {
            let entry = self.entry(table, address, level);
            // SAFETY: `entry` returns a pointer into a table this owns.
            let value = unsafe { entry.read_volatile() };
            if value & PRESENT == 0 {
                return Err(entry);
            }
            table = Frame::containing(value & ADDRESS);
        }
        Ok(self.entry(table, address, 0))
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

/// Whether programs can map memory there.
pub fn is_user_page(page: u64) -> bool {
    USER_PAGES.contains(&page) && page.is_multiple_of(FRAME_SIZE)
}

/// Whether an address is in the lower half, which belongs to programs.
pub fn is_user_address(address: u64) -> bool {
    address < USER_END
}

const fn user_bit(page: u64) -> u64 {
    if page < USER_END { USER } else { 0 }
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
