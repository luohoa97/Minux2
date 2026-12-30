//! Page tables in real memory, and the CPU's side of them. [`kcore::paging`] and
//! [`kcore::space`] decide what goes into them.

use core::{arch::asm, ops::Range};
use kcore::{
    frame::{FRAME_SIZE, Frame, FrameAllocator},
    paging::{self, ENTRIES, Entries, KernelAccess, MapError},
};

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

/// The page tables in memory.
#[derive(Clone, Copy)]
pub struct Tables(DirectMap);

impl Tables {
    /// # Safety
    /// Only `kcore` may use this, for address spaces whose tables are really tables. It
    /// touches nothing else then, as its proofs show.
    pub const unsafe fn new(memory: DirectMap) -> Self {
        Self(memory)
    }

    fn entry(self, table: Frame, index: usize) -> *mut u64 {
        debug_assert!(index < ENTRIES);
        self.0.pointer::<u64>(table).wrapping_add(index)
    }
}

impl Entries for Tables {
    #[inline]
    fn read(&self, table: Frame, index: usize) -> u64 {
        // SAFETY: whoever made this vouched that it's a table, which the direct map covers.
        unsafe { self.entry(table, index).read_volatile() }
    }

    #[inline]
    fn write(&mut self, table: Frame, index: usize, value: u64) {
        // SAFETY: as above.
        unsafe { self.entry(table, index).write_volatile(value) };
    }
}

/// The address space of kernel threads. Every other one has the same kernel half.
pub struct KernelSpace {
    space: paging::AddressSpace<Tables>,
    memory: DirectMap,
}

impl KernelSpace {
    /// An address space with nothing mapped.
    pub fn new(frames: &mut FrameAllocator, memory: DirectMap) -> Result<Self, MapError> {
        let root = new_table(frames, memory)?;
        // SAFETY: the root is a new table, and all others get added below.
        let tables = unsafe { Tables::new(memory) };
        let space = paging::AddressSpace::new(root, tables);
        Ok(Self { space, memory })
    }

    /// Makes a frame of zeros into an address space for a program, with the
    /// same kernel half as this one. The kernel half must not get new top-level
    /// entries afterwards, because they would be missing here.
    ///
    /// # Safety
    /// Nothing else may use the frame.
    pub unsafe fn prepare_user(&mut self, root: Frame) {
        self.space.share_kernel_half(root);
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
        access: KernelAccess,
    ) -> Result<(), MapError> {
        loop {
            match self.space.map_kernel(page, frame, access) {
                Err(MapError::NoTable) => {
                    let table = new_table(frames, self.memory)?;
                    self.space.add_kernel_table(page, table)?;
                }
                result => return result,
            }
        }
    }

    /// Maps one kernel page to a frame, if there are page tables for it.
    ///
    /// # Safety
    /// As for [`Self::map`].
    pub unsafe fn map_with_tables(
        &mut self,
        page: u64,
        frame: Frame,
        access: KernelAccess,
    ) -> Result<(), MapError> {
        self.space.map_kernel(page, frame, access)
    }

    /// Removes one page and returns the frame it pointed to. Page tables that
    /// become empty are kept.
    ///
    /// # Safety
    /// Nothing may use the page afterwards.
    pub unsafe fn unmap(&mut self, page: u64) -> Option<Frame> {
        let frame = self.space.unmap_kernel(page)?;
        forget_page(page);
        Some(frame)
    }

    /// The physical address of the top-level table.
    pub fn root(&self) -> u64 {
        self.space.root().address()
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
}

/// Makes the CPU use the page tables at a physical address.
///
/// # Safety
/// As for [`KernelSpace::activate`].
pub unsafe fn activate(root: u64) {
    // SAFETY: the caller guarantees that execution can continue.
    unsafe { asm!("mov cr3, {}", in(reg) root, options(nostack, preserves_flags)) };
}

/// Drops this CPU's cached copy of the entry for a page.
pub fn forget_page(page: u64) {
    // SAFETY: the CPU just reads the entry again when it needs it.
    unsafe { asm!("invlpg [{}]", in(reg) page, options(nostack, preserves_flags)) };
}

fn new_table(frames: &mut FrameAllocator, memory: DirectMap) -> Result<Frame, MapError> {
    let frame = frames.allocate().ok_or(MapError::OutOfFrames)?;
    // SAFETY: the frame was free, so nothing else uses it, and the direct map
    // covers it.
    unsafe { memory.pointer::<[u64; ENTRIES]>(frame).write([0; ENTRIES]) };
    Ok(frame)
}

/// The frame numbers that lie entirely inside a physical range.
pub fn whole_frames(range: Range<u64>) -> Range<usize> {
    range.start.div_ceil(FRAME_SIZE) as usize..(range.end / FRAME_SIZE) as usize
}
