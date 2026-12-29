//! Userspace programs. For now each has one thread.

use crate::{
    memory::Memory,
    paging::{self, AddressSpace, DirectMap, MapError},
    thread::{self, SpawnError},
    trap::{self, TrapFrame},
};
use kcore::{
    capability::{Capability, Table},
    elf::{self, Elf, ElfError},
    frame::{FRAME_SIZE, Frame, FrameAllocator},
};

/// How many capabilities a program can hold.
pub const HANDLES: usize = 16;

/// The page above the stack stays unmapped, and so does everything between the
/// stack and the program, which catches overflows.
const STACK_TOP: u64 = 0x7fff_ffff_0000;
const STACK_PAGES: u64 = 16;

const _: () = assert!(STACK_TOP - STACK_PAGES * FRAME_SIZE > elf::LOAD_RANGE.end);

const INTERRUPTS_ON: u64 = 1 << 9;
/// This flag always reads as one.
const FLAGS_RESERVED: u64 = 1 << 1;

pub struct Process {
    pub space: AddressSpace,
    pub capabilities: Table<HANDLES>,
    memory: DirectMap,
    entry: u64,
    argument: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LoadError {
    BadProgram(ElfError),
    OutOfMemory,
    TooManyThreads,
}

impl From<MapError> for LoadError {
    fn from(error: MapError) -> Self {
        // The ELF checks and the stack's position rule the others out.
        assert_eq!(error, MapError::OutOfFrames);
        Self::OutOfMemory
    }
}

/// Loads a program and starts it with one argument and the given capabilities,
/// which get the handles 0, 1 and so on. Returns its thread.
pub fn start(
    memory: &mut Memory,
    file: &[u8],
    argument: u64,
    capabilities: &[Capability],
) -> Result<usize, LoadError> {
    let elf = Elf::parse(file).map_err(LoadError::BadProgram)?;
    let mut table = Table::new();
    for &capability in capabilities {
        table.insert(capability).expect("too many capabilities");
    }

    let mut space = memory.space.new_user(&mut memory.frames)?;
    if let Err(error) = load(&mut space, &mut memory.frames, memory.direct_map, &elf) {
        // SAFETY: the address space never ran, and owns all its frames.
        unsafe { space.destroy_user(&mut memory.frames) };
        return Err(error.into());
    }
    let process = Process {
        space,
        capabilities: table,
        memory: memory.direct_map,
        entry: elf.entry(),
        argument,
    };
    thread::spawn_process(memory, enter, process).map_err(|(error, process)| {
        // SAFETY: as above.
        unsafe { process.space.destroy_user(&mut memory.frames) };
        match error {
            SpawnError::TooManyThreads => LoadError::TooManyThreads,
            SpawnError::OutOfMemory => LoadError::OutOfMemory,
        }
    })
}

/// Maps and fills a program's segments and its stack.
fn load(
    space: &mut AddressSpace,
    frames: &mut FrameAllocator,
    memory: DirectMap,
    elf: &Elf,
) -> Result<(), MapError> {
    for segment in elf.segments() {
        let access = match segment.access {
            elf::Access::Read => paging::Access::Read,
            elf::Access::ReadWrite => paging::Access::ReadWrite,
            elf::Access::Execute => paging::Access::Execute,
        };
        let data = segment.address..segment.address + segment.data.len() as u64;
        for page in segment.pages().step_by(FRAME_SIZE as usize) {
            let frame = map_zeroed(space, frames, memory, page, access)?;
            // The part of the file that belongs in this page, if any.
            let start = data.start.max(page);
            let end = data.end.min(page + FRAME_SIZE);
            if start < end {
                let from =
                    &segment.data[(start - data.start) as usize..(end - data.start) as usize];
                let to = memory
                    .pointer::<u8>(frame)
                    .wrapping_add((start - page) as usize);
                // SAFETY: the frame is new, and the range lies inside it.
                unsafe { to.copy_from_nonoverlapping(from.as_ptr(), from.len()) };
            }
        }
    }
    for page in 1..=STACK_PAGES {
        let page = STACK_TOP - page * FRAME_SIZE;
        map_zeroed(space, frames, memory, page, paging::Access::ReadWrite)?;
    }
    Ok(())
}

/// Maps a new frame full of zeros, so no program sees what was there before.
fn map_zeroed(
    space: &mut AddressSpace,
    frames: &mut FrameAllocator,
    memory: DirectMap,
    page: u64,
    access: paging::Access,
) -> Result<Frame, MapError> {
    let frame = frames.allocate().ok_or(MapError::OutOfFrames)?;
    // SAFETY: the frame was free, so nothing else uses it.
    let result = unsafe {
        memory
            .pointer::<[u8; FRAME_SIZE as usize]>(frame)
            .write_bytes(0, 1);
        space.map(frames, page, frame, access)
    };
    if result.is_err() {
        frames.free(frame).expect("the frame was just allocated");
    }
    result.map(|()| frame)
}

/// First runs in the kernel on the new thread, and then leaves for userspace.
extern "C" fn enter(_: usize) {
    let frame = thread::with_process(|process| TrapFrame {
        rdi: process.argument,
        rip: process.entry,
        cs: u64::from(crate::gdt::USER_CODE),
        rflags: INTERRUPTS_ON | FLAGS_RESERVED,
        // As if the entry point had been called: the return address is zero.
        rsp: STACK_TOP - 8,
        ss: u64::from(crate::gdt::USER_DATA),
        ..TrapFrame::default()
    });
    // SAFETY: the program is loaded, and the scheduler made its address space
    // active before it switched here.
    unsafe { trap::enter_user(&frame) }
}

#[derive(Debug)]
pub struct BadAddress;

impl Process {
    /// Copies from the program's memory, if the program could read all of it.
    pub fn read(&self, address: u64, buffer: &mut [u8]) -> Result<(), BadAddress> {
        for (offset, byte) in (0..).zip(buffer) {
            let address = address.checked_add(offset).ok_or(BadAddress)?;
            let physical = self.space.user_address(address).ok_or(BadAddress)?;
            // SAFETY: user pages are always RAM, which the direct map covers.
            // The program isn't running, so nothing writes there meanwhile.
            *byte = unsafe { (self.memory.address(physical) as *const u8).read_volatile() };
        }
        Ok(())
    }
}
