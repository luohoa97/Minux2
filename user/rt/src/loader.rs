//! Loads other programs, with memory and capabilities that this one holds.

use crate::{
    object::{self, Source, copy_to, delete, make, map, map_table, unmap},
    syscall,
};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use core::slice;
use elf::Elf;
use start_page::Builder;

/// The page above the stack stays unmapped, and so does everything between the
/// stack and the program, which catches overflows.
const STACK_TOP: u64 = 0x7fff_ffff_0000;
const STACK_PAGES: u64 = 16;
/// The lowest address of the stack.
pub(crate) const STACK_START: u64 = STACK_TOP - STACK_PAGES * FRAME_SIZE;

/// Where a program maps memory for a moment. The loader adds page tables for
/// this to every program, so that one page here always works.
pub const WINDOW: u64 = 0x7fff_ff00_0000;

/// The page tables for the window are enough for this too.
const _: () = assert!(WINDOW >> 21 == abi::START_PAGE >> 21 && WINDOW != abi::START_PAGE);

const _: () = assert!(WINDOW > elf::LOAD_RANGE.end);
const _: () = assert!(WINDOW < STACK_TOP - (STACK_PAGES + 1) * FRAME_SIZE);

#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    BadProgram,
    Kernel(Error),
}

impl From<Error> for LoadError {
    fn from(error: Error) -> Self {
        Self::Kernel(error)
    }
}

/// A program that is loaded, by the handles this program has for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Child {
    pub thread: u64,
    pub space: u64,
    pub capabilities: u64,
    /// The frame of its start page.
    page: u64,
    entry: u64,
}

/// How much memory [`Child::load`] takes at most, in frames.
pub fn frames_for(file: &[u8]) -> Result<u64, LoadError> {
    const REGISTERS_AND_TABLES: u64 = 23 + abi::TABLE_FRAMES;
    let elf = Elf::parse(file).map_err(|_| LoadError::BadProgram)?;
    let pages = |range: core::ops::Range<u64>| (range.end - range.start).div_ceil(FRAME_SIZE);
    let pages: u64 = elf.segments().map(|segment| pages(segment.pages())).sum();
    // Each page table is for 512 pages.
    Ok(pages + pages / 512 + STACK_PAGES + REGISTERS_AND_TABLES)
}

impl Child {
    /// Loads a program, with all its memory from `region`, or an
    /// [account](crate::pool::Account) of its own. `own_space` is the
    /// address space of the calling program, which must have page tables for
    /// [`WINDOW`]. After an error, free the memory.
    pub fn load(own_space: u64, region: impl Source, file: &[u8]) -> Result<Self, LoadError> {
        let elf = Elf::parse(file).map_err(|_| LoadError::BadProgram)?;
        let space = make(region, kind::SPACE)?;
        for segment in elf.segments() {
            let access = match segment.access {
                elf::Access::Read => access::READ,
                elf::Access::ReadWrite => access::READ_WRITE,
                elf::Access::Execute => access::EXECUTE,
            };
            for page in segment.pages().step_by(FRAME_SIZE as usize) {
                let frame = make(region, kind::FRAME)?;
                let (offset, data) = segment.data_in(page);
                fill(own_space, frame, offset, data)?;
                map_with_tables(region, space, frame, page, access)?;
                delete(frame)?;
            }
        }
        for page in 1..=STACK_PAGES {
            let frame = make(region, kind::FRAME)?;
            let page = STACK_TOP - page * FRAME_SIZE;
            map_with_tables(region, space, frame, page, access::READ_WRITE)?;
            delete(frame)?;
        }
        add_tables(region, space, WINDOW)?;
        let page = make(region, kind::FRAME)?;
        // SAFETY: the other program isn't running yet.
        unsafe { map(space, page, abi::START_PAGE, access::READ) }?;
        Ok(Self {
            thread: make(region, kind::THREAD)?,
            space,
            capabilities: make(region, kind::CAPABILITIES)?,
            page,
            entry: elf.entry(),
        })
    }

    /// Fills in what the program can read about how it was started. Without this,
    /// it finds nothing there.
    pub fn describe(self, own_space: u64, page: &Builder) -> Result<(), Error> {
        fill(own_space, self.page, 0, page.bytes())
    }

    /// Gives the program a copy of a capability. Its handles count up from 0.
    pub fn grant(self, handle: u64, rights: u8, badge: u64) -> Result<u64, Error> {
        copy_to(self.capabilities, handle, rights, badge)
    }

    pub fn start(self, argument: u64) -> Result<(), Error> {
        // As if the entry point had been called: the return address is zero.
        let stack = STACK_TOP - 8;
        let arguments = [
            self.thread,
            self.space,
            self.capabilities,
            self.entry,
            stack,
            argument,
        ];
        // SAFETY: the new thread runs in another address space.
        unsafe { syscall(abi::START, arguments) }.map(|_| ())
    }

    /// The same program, but another thread that isn't started yet.
    pub fn with_thread(self, thread: u64) -> Self {
        Self { thread, ..self }
    }

    /// Deletes the handles to it. The program itself carries on.
    pub fn forget(self) -> Result<(), Error> {
        delete(self.thread)?;
        self.forget_all_but_thread()
    }

    /// The same, but keeps the thread to see when it ends.
    pub fn forget_all_but_thread(self) -> Result<(), Error> {
        delete(self.page)?;
        delete(self.space)?;
        delete(self.capabilities)
    }
}

/// Adds the page tables that an address still needs.
pub fn add_tables(region: impl Source, space: u64, address: u64) -> Result<(), Error> {
    // There are three levels below the root.
    for _ in 0..3 {
        let table = make(region, kind::PAGE_TABLE)?;
        let result = map_table(space, table, address);
        delete(table)?;
        match result {
            // It has them all. The spare table goes unused.
            Err(Error::AlreadyMapped) => return Ok(()),
            result => result?,
        }
    }
    Ok(())
}

/// Maps a frame in another program.
fn map_with_tables(
    region: impl Source,
    space: u64,
    frame: u64,
    address: u64,
    access: u64,
) -> Result<(), Error> {
    // SAFETY: the other program isn't running yet.
    match unsafe { map(space, frame, address, access) } {
        Err(Error::NoPageTable) => {
            add_tables(region, space, address)?;
            // SAFETY: as above.
            unsafe { map(space, frame, address, access) }
        }
        result => result,
    }
}

/// Writes to a new frame through the window.
pub fn fill(own_space: u64, frame: u64, offset: usize, data: &[u8]) -> Result<(), Error> {
    // SAFETY: only this function and `read_shared` use the window, one at a
    // time. No other program has the frame yet, and it's one page long.
    unsafe {
        map(own_space, frame, WINDOW, access::READ_WRITE)?;
        let page = slice::from_raw_parts_mut(WINDOW as *mut u8, FRAME_SIZE as usize);
        page[offset..offset + data.len()].copy_from_slice(data);
        unmap(own_space, WINDOW)
    }
}

/// Copies the start of a frame that another program shares. That program can
/// still write to the frame, so only look at the copy.
pub fn read_shared(own_space: u64, frame: u64, copy: &mut [u8]) -> Result<(), Error> {
    if copy.len() > FRAME_SIZE as usize {
        return Err(Error::TooLong);
    }
    // SAFETY: as in `fill`, except that others may write to the frame, so these
    // are volatile reads and never become a reference.
    unsafe {
        map(own_space, frame, WINDOW, access::READ)?;
        for (offset, byte) in copy.iter_mut().enumerate() {
            *byte = (WINDOW as *const u8).add(offset).read_volatile();
        }
        unmap(own_space, WINDOW)
    }
}

/// Writes to the start of a frame in order to share it.
pub fn write_shared(own_space: u64, frame: u64, data: &[u8]) -> Result<(), Error> {
    if data.len() > FRAME_SIZE as usize {
        return Err(Error::TooLong);
    }
    fill(own_space, frame, 0, data)
}

/// The rights a reader of shared memory needs.
pub const SHARE_READ_ONLY: u8 = rights::READ;

/// Maps a whole file that was loaded with the kernel, with page tables from
/// `memory`.
///
/// # Safety
/// Nothing in this program may use the addresses from `start` on that the file
/// needs, ever.
pub unsafe fn map_whole_file(
    file: u64,
    space: u64,
    memory: impl Source,
    start: u64,
) -> Result<&'static [u8], Error> {
    let (length, _) = object::file(file)?;
    for page in 0..length.div_ceil(FRAME_SIZE) {
        let address = start + page * FRAME_SIZE;
        // SAFETY: passed on to the caller.
        let map = || unsafe { object::map_file(space, file, address, page) };
        match map() {
            Err(Error::NoPageTable) => {
                add_tables(memory, space, address)?;
                map()?;
            }
            result => result?,
        }
    }
    // SAFETY: it's mapped now, and never changes.
    Ok(unsafe { core::slice::from_raw_parts(start as *const u8, length as usize) })
}
