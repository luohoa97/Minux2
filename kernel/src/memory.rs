//! Takes over physical and virtual memory from the bootloader.

use crate::{
    limine::{self, Region, RegionKind},
    paging::{DirectMap, KernelSpace, whole_frames},
};
use core::{mem::size_of, ops::Range, slice};
use kcore::{
    frame::{FRAME_SIZE, Frame, FrameAllocator, State},
    object::Record,
    paging::{KernelAccess, MapError},
};

/// Device registers are mapped from here up, in a part of the address space
/// that neither the direct map nor the kernel image reaches.
const DEVICES: u64 = 0xffff_ff00_0000_0000;

/// The registers of a TPM, one page for each of its localities.
const TPM: Range<u64> = 0xfed4_0000..0xfed4_5000;

/// Physical addresses that can't be the registers of a device that programs may
/// have, in frames.
#[derive(Clone, Copy)]
pub struct Occupied {
    ranges: [(u32, u32); Self::MAX],
    count: usize,
}

impl Occupied {
    const MAX: usize = 64;

    /// Everything that the bootloader knows about, which is memory of any kind and
    /// the screen. Also the old devices below 1 MiB and the interrupt controllers, but not the
    /// TPM. PCs have that at a fixed place between those, and the kernel doesn't use it.
    fn collect() -> Self {
        let mut all = Self {
            ranges: [(0, 0); Self::MAX],
            count: 0,
        };
        all.add(0..0x10_0000);
        all.add(0xfec0_0000..TPM.start);
        all.add(TPM.end..0xff00_0000);
        for region in limine::memory_map().into_iter().flatten() {
            all.add(region.range());
        }
        all
    }

    /// Memory that belongs to the firmware.
    fn collect_firmware() -> Self {
        let mut all = Self {
            ranges: [(0, 0); Self::MAX],
            count: 0,
        };
        for region in limine::memory_map().into_iter().flatten() {
            if matches!(
                region.kind,
                RegionKind::Reserved
                    | RegionKind::AcpiTables
                    | RegionKind::AcpiMemory
                    | RegionKind::ReservedMapped
            ) {
                all.add(region.range());
            }
        }
        all
    }

    fn add(&mut self, range: Range<u64>) {
        let first = u32::try_from(range.start / FRAME_SIZE);
        let end = range.end.div_ceil(FRAME_SIZE);
        // No capability reaches what is beyond these numbers.
        let Ok(first) = first else { return };
        let end = u32::try_from(end).unwrap_or(u32::MAX);
        if self.count > 0 && self.ranges[self.count - 1].1 == first {
            self.ranges[self.count - 1].1 = end;
            return;
        }
        assert!(self.count < Self::MAX, "too many regions of memory");
        self.ranges[self.count] = (first, end);
        self.count += 1;
    }

    pub fn contains(&self, frame: u32) -> bool {
        let ranges = &self.ranges[..self.count];
        // The very last frame could be cut off above.
        frame == u32::MAX
            || ranges
                .iter()
                .any(|(first, end)| (*first..*end).contains(&frame))
    }
}

pub struct Memory {
    pub frames: FrameAllocator<'static>,
    pub space: KernelSpace,
    pub direct_map: DirectMap,
    /// For the objects that programs make after boot. One for every frame.
    pub records: &'static mut [Record],
    pub occupied: Occupied,
    pub firmware: Occupied,
    next_device: u64,
}

/// Builds the frame allocator and the kernel's page tables, and switches to
/// them.
///
/// Memory the bootloader used stays reserved until
/// [`Memory::reclaim_bootloader`], because the boot stack is there.
///
/// # Safety
/// Call once, before anything else uses free memory or changes page tables.
pub unsafe fn init() -> Memory {
    let regions = || limine::memory_map().expect("no memory map from the bootloader");
    let usable = || regions().filter(|r| r.kind == RegionKind::Usable);

    // SAFETY: Limine maps all usable memory at this offset, and the new tables
    // below do the same.
    let direct_map =
        unsafe { DirectMap::new(limine::direct_map_offset().expect("no direct map offset")) };

    // Two tables have one entry per frame, up to the last usable one. They go
    // at the start of the largest usable region.
    let count = usable().map(|r| whole_frames(r.range()).end).max();
    let count = count.expect("no usable memory");
    let largest = usable().max_by_key(|r| r.length).expect("no usable memory");
    let records_size = (count * size_of::<Record>()) as u64;
    let table_size = records_size + (count * size_of::<State>()) as u64;
    assert!(table_size <= largest.length, "no room for the frame tables");
    let table = largest.base..(largest.base + table_size).next_multiple_of(FRAME_SIZE);

    // SAFETY: the tables are in usable memory that is never released below, so
    // nothing else ever points there. They don't overlap, and records come
    // first because they need the larger alignment. Filling them first makes
    // every entry valid.
    let (records, states) = unsafe {
        let records = direct_map.address(table.start) as *mut Record;
        let states = records.add(count).cast::<State>();
        for i in 0..count {
            records.add(i).write(Record::RESERVED);
            states.add(i).write(State::Reserved);
        }
        (
            slice::from_raw_parts_mut(records, count),
            slice::from_raw_parts_mut(states, count),
        )
    };
    let mut frames = FrameAllocator::new(states);
    for region in usable() {
        let start = if region.base == table.start {
            table.end
        } else {
            region.base
        };
        frames.release(whole_frames(start..region.range().end));
    }

    let mut space = KernelSpace::new(&mut frames, direct_map).expect("no memory for page tables");
    map_ram(&mut space, &mut frames, direct_map, regions());
    map_modules(&mut space, &mut frames, direct_map);
    map_kernel(&mut space, &mut frames);
    // SAFETY: the kernel image, all RAM and so the boot stack are now mapped
    // where Limine had them.
    unsafe { space.activate() };

    Memory {
        frames,
        space,
        direct_map,
        records,
        occupied: Occupied::collect(),
        firmware: Occupied::collect_firmware(),
        next_device: DEVICES,
    }
}

/// Maps all RAM the kernel may touch, except its own image, which would
/// otherwise have a writable alias of its code.
fn map_ram(
    space: &mut KernelSpace,
    frames: &mut FrameAllocator,
    direct_map: DirectMap,
    regions: impl Iterator<Item = &'static Region>,
) {
    for region in regions {
        if !matches!(region.kind, RegionKind::Usable | RegionKind::Bootloader) {
            continue;
        }
        for number in whole_frames(region.range()) {
            let physical = number as u64 * FRAME_SIZE;
            // SAFETY: Limine already mapped this RAM the same way.
            unsafe {
                space.map(
                    frames,
                    direct_map.address(physical),
                    Frame::containing(physical),
                    KernelAccess::ReadWrite,
                )
            }
            .expect("mapping RAM");
        }
    }
}

/// Maps the files loaded with the kernel, read-only.
fn map_modules(space: &mut KernelSpace, frames: &mut FrameAllocator, direct_map: DirectMap) {
    for (_, contents) in limine::modules() {
        let start = contents.as_ptr() as u64;
        // The protocol starts each file on a page of its own.
        for page in (start..start + contents.len() as u64).step_by(FRAME_SIZE as usize) {
            let frame = Frame::containing(page - direct_map.address(0));
            // SAFETY: Limine has the file mapped at the same address.
            unsafe { space.map(frames, page, frame, KernelAccess::Read) }
                .expect("mapping a module");
        }
    }
}

/// Maps each part of the kernel image with only the access it needs.
fn map_kernel(space: &mut KernelSpace, frames: &mut FrameAllocator) {
    unsafe extern "C" {
        static __text_start: u8;
        static __text_end: u8;
        static __rodata_start: u8;
        static __rodata_end: u8;
        static __data_start: u8;
        static __data_end: u8;
    }
    let (physical_base, virtual_base) =
        limine::kernel_address().expect("no kernel address from the bootloader");

    let mut map = |range: Range<*const u8>, access| {
        for page in (range.start as u64..range.end as u64).step_by(FRAME_SIZE as usize) {
            let frame = Frame::containing(page - virtual_base + physical_base);
            // SAFETY: this is where Limine loaded the image, and the access
            // matches how the linker script groups the sections.
            unsafe { space.map(frames, page, frame, access) }.expect("mapping the kernel");
        }
    };
    map(
        &raw const __text_start..&raw const __text_end,
        KernelAccess::Execute,
    );
    map(
        &raw const __rodata_start..&raw const __rodata_end,
        KernelAccess::Read,
    );
    map(
        &raw const __data_start..&raw const __data_end,
        KernelAccess::ReadWrite,
    );
}

impl Memory {
    /// Frees the memory the bootloader used.
    ///
    /// # Safety
    /// Nothing may use the boot stack or a response from the bootloader again.
    pub unsafe fn reclaim_bootloader(&mut self) {
        // The memory map is in this memory too, but releasing a frame doesn't
        // change its contents, and nothing allocates during the loop.
        for region in limine::memory_map().into_iter().flatten() {
            if region.kind == RegionKind::Bootloader {
                self.frames.release(whole_frames(region.range()));
            }
        }
    }

    /// Maps a free frame at a page in the kernel's address space.
    pub fn map_new_page(&mut self, page: u64, access: KernelAccess) -> Result<(), MapError> {
        let frame = self.frames.allocate().ok_or(MapError::OutOfFrames)?;
        // SAFETY: the frame was free, so no other mapping matters.
        let result = unsafe { self.space.map(&mut self.frames, page, frame, access) };
        if result.is_err() {
            self.frames
                .free(frame)
                .expect("the frame was just allocated");
        }
        result
    }

    /// Undoes [`Memory::map_new_page`].
    ///
    /// # Safety
    /// Nothing may use the page afterwards.
    pub unsafe fn unmap_and_free(&mut self, page: u64) {
        // SAFETY: the caller no longer uses the page.
        let frame = unsafe { self.space.unmap(page) }.expect("the page was mapped");
        self.frames.free(frame).expect("the frame was allocated");
    }

    /// Maps one page of device registers.
    ///
    /// # Safety
    /// `physical` must be the registers of a device, not RAM.
    pub unsafe fn map_device(&mut self, physical: u64) -> *mut u32 {
        let page = self.next_device;
        self.next_device += FRAME_SIZE;
        // SAFETY: the page is new and the caller vouches for the registers.
        unsafe {
            self.space.map(
                &mut self.frames,
                page,
                Frame::containing(physical),
                KernelAccess::Device,
            )
        }
        .expect("mapping a device");
        (page + physical % FRAME_SIZE) as *mut u32
    }
}
