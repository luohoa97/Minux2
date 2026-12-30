//! Starts programs: the way into userspace, and the loader for the first one.
//! That one loads all the others itself.

use crate::{
    gdt,
    kernel::{self, Files, Kernel, Screen},
    memory::Memory,
    println, smp,
    thread::{self, Program},
    trap::{self, TrapFrame},
};
use abi::{Error, init};
use elf::Elf;
use kcore::{
    capability::{Capability, Object, Span},
    frame::FRAME_SIZE,
    object::{Kind, ObjectId},
    paging::{Access, MapError},
    space::Mappable,
};

/// The page above the stack stays unmapped, and so does everything between the
/// stack and the program, which catches overflows.
const STACK_TOP: u64 = 0x7fff_ffff_0000;
const STACK_PAGES: u64 = 16;

const _: () = assert!(STACK_TOP - STACK_PAGES * FRAME_SIZE > elf::LOAD_RANGE.end);

/// More than there can be. Any others would stay unused.
const MAX_REGIONS: usize = 32;

const INTERRUPTS_ON: u64 = 1 << 9;
/// This flag always reads as one.
const FLAGS_RESERVED: u64 = 1 << 1;
/// What a program starts with.
pub const FLAGS: u64 = INTERRUPTS_ON | FLAGS_RESERVED;

/// Hands all free memory and every device to the first program, and starts it.
/// Returns its thread.
pub fn start_init(
    memory: Memory,
    screen: Option<Screen>,
    files: Files,
    file: &[u8],
    argument: u32,
) -> ObjectId {
    let mut regions = [None; MAX_REGIONS];
    let mut count = 0;
    let mut largest = (0, None);
    kernel::take_over(memory, screen, files, |id, size| {
        if count < MAX_REGIONS {
            regions[count] = Some(id);
            count += 1;
        }
        if size > largest.0 {
            largest = (size, Some(id));
        }
    });
    println!("{count} regions of untyped memory");
    let region = largest.1.expect("no memory for programs");
    kernel::with(|kernel| {
        load_init(kernel, region, file, |kernel, space, table| {
            let everything = |first, last| Span::new(first, last).expect("a fixed range");
            let fixed = [
                Object::Log,
                Object::Memory(space),
                Object::Memory(table),
                Object::Ports(everything(0, u16::MAX.into())),
                Object::Interrupts(everything(0, 15)),
                Object::Screen,
                Object::Registers(everything(0, u32::MAX)),
                Object::Dma,
                Object::Urgency(everything(0, abi::urgency::HIGHEST as u32)),
            ];
            let memory = regions.into_iter().flatten().map(Object::Memory);
            let count_files = files.iter().flatten().count();
            let files = (0..count_files).map(|i| Object::File(i as u8));
            let all = fixed.into_iter().chain(memory).chain(files);
            for (handle, object) in (0..).zip(all) {
                let capability = Capability::new(object);
                assert_eq!(kernel.insert(table, capability), Ok(handle));
            }
            (count_files as u64) << 48 | (count as u64) << 32 | u64::from(argument)
        })
    })
    .expect("loading the first program")
}

const _: () = assert!(init::LOG == 0 && init::SPACE == 1 && init::CAPABILITIES == 2);
const _: () = assert!(init::PORTS == 3 && init::INTERRUPTS == 4 && init::SCREEN == 5);
const _: () = assert!(init::REGISTERS == 6 && init::DMA == 7 && init::URGENCY == 8);
const _: () = assert!(init::FIRST_REGION == 9);

/// Loads and starts a program with memory from `region`. `prepare` fills its
/// capability table and returns its argument.
fn load_init(
    kernel: &mut Kernel,
    region: ObjectId,
    file: &[u8],
    prepare: impl FnOnce(&mut Kernel, ObjectId, ObjectId) -> u64,
) -> Result<ObjectId, Error> {
    let elf = Elf::parse(file).expect("the first program isn't valid");
    let space = kernel.retype(region, Kind::Space, 0)?;
    for segment in elf.segments() {
        let access = match segment.access {
            elf::Access::Read => Access::Read,
            elf::Access::ReadWrite => Access::ReadWrite,
            elf::Access::Execute => Access::Execute,
        };
        for page in segment.pages().step_by(FRAME_SIZE as usize) {
            let frame = map_new(kernel, region, space, page, access)?;
            let (offset, data) = segment.data_in(page..page + FRAME_SIZE);
            let data = &file[data.start as usize..data.end as usize];
            kernel.fill(frame, offset as usize, data);
        }
    }
    for page in 1..=STACK_PAGES {
        let page = STACK_TOP - page * FRAME_SIZE;
        map_new(kernel, region, space, page, Access::ReadWrite)?;
    }
    map_new(kernel, region, space, abi::START_PAGE, Access::Read)?;
    let capabilities = kernel.retype(region, Kind::Capabilities, 0)?;
    let thread = kernel.retype(region, Kind::Thread, 0)?;
    let program = Program {
        space,
        capabilities,
        entry: elf.entry(),
        // As if the entry point had been called: the return address is zero.
        stack: STACK_TOP - 8,
        argument: prepare(kernel, space, capabilities),
    };
    kernel.start(thread, program)?;
    Ok(thread)
}

/// Maps a new frame, with new page tables where needed.
fn map_new(
    kernel: &mut Kernel,
    region: ObjectId,
    space: ObjectId,
    page: u64,
    access: Access,
) -> Result<ObjectId, Error> {
    let frame = kernel.retype(region, Kind::Frame, 0)?;
    loop {
        match kernel.map(space, page, Mappable::new(frame, access)) {
            Ok(()) => return Ok(frame),
            Err(MapError::NoTable) => {
                let table = kernel.retype(region, Kind::PageTable, 0)?;
                let added = kernel.map_table(space, table, page);
                added.map_err(kernel::map_error)?;
            }
            Err(error) => return Err(kernel::map_error(error)),
        }
    }
}

/// First runs in the kernel on the new thread, and then leaves for userspace.
pub extern "C" fn enter(_: usize) {
    let program = thread::program();
    let frame = TrapFrame {
        rdi: program.argument,
        rip: program.entry,
        cs: u64::from(gdt::USER_CODE),
        rflags: FLAGS,
        rsp: program.stack,
        ss: u64::from(gdt::USER_DATA),
        ..TrapFrame::default()
    };
    smp::release();
    // SAFETY: the scheduler made the program's address space active before it
    // switched here. If the entry point is no good, only the program faults.
    unsafe { trap::enter_user(&frame) }
}
