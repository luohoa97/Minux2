//! The parts of the Limine boot protocol the kernel uses.
//!
//! Limine finds these statics by their magic numbers and fills in the
//! responses before it enters the kernel.
//! <https://github.com/limine-bootloader/limine-protocol/blob/trunk/PROTOCOL.md>

use core::{
    ffi::{CStr, c_char},
    mem::offset_of,
    ops::Range,
    ptr, slice,
    sync::atomic::{AtomicPtr, AtomicU64, Ordering},
};

use crate::{bochs, kernel::Screen};
use kcore::frame::FRAME_SIZE;

const COMMON_MAGIC: [u64; 2] = [0xc7b1_dd30_df4c_8b88, 0x0a82_e883_a194_f07b];
const BASE_REVISION: u64 = 6;

#[used]
#[unsafe(link_section = ".limine_requests_start")]
static START_MARKER: [u64; 4] = [
    0xf6b8_f4b3_9de7_d1ae,
    0xfab9_1a69_40fc_b9cf,
    0x785c_6ed0_15d3_e316,
    0x181e_920a_7852_b9d9,
];

#[used]
#[unsafe(link_section = ".limine_requests_end")]
static END_MARKER: [u64; 2] = [0xadc0_e053_1bb1_0d03, 0x9572_709f_3176_4c62];

// Atomics, because the bootloader writes to these behind the compiler's back.
#[used]
#[unsafe(link_section = ".limine_requests")]
static REVISION_TAG: [AtomicU64; 3] = [
    AtomicU64::new(0xf956_2b2d_5c95_a6c8),
    AtomicU64::new(0x6a7b_3849_4453_6bdc),
    AtomicU64::new(BASE_REVISION),
];

/// Has flags after what all requests have. The bootloader only starts the other CPUs if
/// there is this request.
#[repr(C)]
struct CpuRequest {
    request: Request<CpuResponse>,
    flags: u64,
}

#[repr(C)]
struct Request<T> {
    id: [u64; 4],
    revision: u64,
    response: AtomicPtr<T>,
}

impl<T> Request<T> {
    const fn new(id: [u64; 2]) -> Self {
        Self {
            id: [COMMON_MAGIC[0], COMMON_MAGIC[1], id[0], id[1]],
            revision: 0,
            response: AtomicPtr::new(ptr::null_mut()),
        }
    }

    fn response(&self) -> Option<&'static T> {
        // SAFETY: Limine leaves this null or points it at a valid response,
        // which nothing changes afterwards.
        unsafe { self.response.load(Ordering::Relaxed).as_ref() }
    }
}

#[repr(C)]
struct CmdlineResponse {
    revision: u64,
    cmdline: *const c_char,
}

#[repr(C)]
struct DateResponse {
    revision: u64,
    seconds: i64,
}

#[repr(C)]
struct TablesResponse {
    revision: u64,
    address: u64,
}

#[repr(C)]
struct DirectMapResponse {
    revision: u64,
    offset: u64,
}

#[repr(C)]
struct MemoryMapResponse {
    revision: u64,
    count: u64,
    entries: *const &'static Region,
}

#[repr(C)]
struct KernelAddressResponse {
    revision: u64,
    physical: u64,
    virtual_: u64,
}

#[repr(C)]
struct ModuleResponse {
    revision: u64,
    count: u64,
    files: *const &'static File,
}

#[repr(C)]
struct ScreenResponse {
    revision: u64,
    count: u64,
    screens: *const &'static Framebuffer,
}

/// There are more fields after these.
#[repr(C)]
struct Framebuffer {
    address: u64,
    width: u64,
    height: u64,
    pitch: u64,
    bits_per_pixel: u16,
    memory_model: u8,
    /// Size and shift of red, green and blue.
    masks: [u8; 6],
}

#[repr(C)]
struct CpuResponse {
    revision: u64,
    flags: u32,
    /// The APIC of the CPU that runs the kernel.
    first: u32,
    count: u64,
    cpus: *const &'static Cpu,
}

/// A CPU that waits in the bootloader's code, unless it's the first one.
#[repr(C)]
pub struct Cpu {
    processor: u32,
    /// The number of its APIC.
    pub apic: u32,
    reserved: u64,
    /// The CPU jumps there as soon as this isn't null.
    entry: AtomicPtr<()>,
    argument: AtomicU64,
}

/// Where the entry point finds its argument.
pub const CPU_ARGUMENT: usize = offset_of!(Cpu, argument);

impl Cpu {
    /// Makes the CPU jump to `entry`, with this in `rdi`.
    pub fn start(&self, entry: unsafe extern "C" fn() -> !, argument: u64) {
        self.argument.store(argument, Ordering::Relaxed);
        self.entry.store(entry as *mut (), Ordering::Release);
    }
}

/// A file Limine loaded with the kernel. There are more fields after these.
#[repr(C)]
struct File {
    revision: u64,
    address: *const u8,
    size: u64,
    path: *const c_char,
    name: *const c_char,
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(transparent)]
pub struct RegionKind(u64);

#[allow(non_upper_case_globals)] // reads like the enum it would be, if unknown values were allowed
impl RegionKind {
    pub const Usable: Self = Self(0);
    /// Whatever the firmware keeps, tables included.
    pub const Reserved: Self = Self(1);
    pub const AcpiTables: Self = Self(2);
    pub const AcpiMemory: Self = Self(3);
    pub const Bootloader: Self = Self(5);
    /// Reserved memory that the bootloader mapped.
    pub const ReservedMapped: Self = Self(8);
}

#[repr(C)]
pub struct Region {
    pub base: u64,
    pub length: u64,
    pub kind: RegionKind,
}

impl Region {
    pub fn range(&self) -> Range<u64> {
        self.base..self.base + self.length
    }
}

#[used]
#[unsafe(link_section = ".limine_requests")]
static CMDLINE: Request<CmdlineResponse> =
    Request::new([0x4b16_1536_e598_651e, 0xb390_ad4a_2f1f_303a]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static DATE: Request<DateResponse> = Request::new([0x5027_46e1_84c0_88aa, 0xfbc5_ec83_e632_7893]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static TABLES: Request<TablesResponse> =
    Request::new([0xc5e7_7b6b_397e_7b43, 0x2763_7845_accd_cf3c]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static DIRECT_MAP: Request<DirectMapResponse> =
    Request::new([0x48dc_f1cb_8ad2_b852, 0x6398_4e95_9a98_244b]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static MEMORY_MAP: Request<MemoryMapResponse> =
    Request::new([0x67cf_3d9d_378a_806f, 0xe304_acdf_c50c_3c62]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static KERNEL_ADDRESS: Request<KernelAddressResponse> =
    Request::new([0x71ba_7686_3cc5_5f63, 0xb264_4a48_c516_a487]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static MODULES: Request<ModuleResponse> =
    Request::new([0x3e7e_2797_02be_32af, 0xca1c_4f3b_d128_0cee]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static SCREENS: Request<ScreenResponse> =
    Request::new([0x9d58_27dc_d881_dd75, 0xa314_8604_f6fa_b11b]);

#[used]
#[unsafe(link_section = ".limine_requests")]
static CPUS: CpuRequest = CpuRequest {
    request: Request::new([0x95a6_7b81_9a1b_857e, 0xa0b6_1b72_3b6a_73e0]),
    flags: 0,
};

/// Limine sets the tag's last word to 0 when it supports the revision.
pub fn base_revision_supported() -> bool {
    REVISION_TAG[2].load(Ordering::Relaxed) == 0
}

/// When the computer started, in seconds since 1970, by its battery-backed clock.
pub fn date_at_boot() -> Option<u64> {
    u64::try_from(DATE.response()?.seconds).ok()
}

/// All CPUs but this one.
pub fn other_cpus() -> impl Iterator<Item = &'static Cpu> {
    let (first, cpus): (_, &[&Cpu]) = match CPUS.request.response() {
        // SAFETY: Limine points `cpus` at `count` valid pointers.
        Some(r) if r.count > 0 => (r.first, unsafe {
            slice::from_raw_parts(r.cpus, r.count as usize)
        }),
        _ => (0, &[]),
    };
    cpus.iter().copied().filter(move |cpu| cpu.apic != first)
}

/// The number of this CPU's APIC, if there are others.
pub fn first_apic() -> Option<u32> {
    CPUS.request.response().map(|r| r.first)
}

/// The physical address where the firmware's ACPI tables start.
pub fn firmware_tables() -> Option<u64> {
    TABLES.response()?.address.checked_sub(direct_map_offset()?)
}

/// Where Limine maps physical address 0.
pub fn direct_map_offset() -> Option<u64> {
    DIRECT_MAP.response().map(|r| r.offset)
}

/// The first screen, if its pixels have the format that `abi` promises.
pub fn screen() -> Option<Screen> {
    const RGB: u8 = 1;
    let response = SCREENS.response()?;
    if response.count == 0 {
        return None;
    }
    // SAFETY: Limine points `screens` at `count` valid pointers.
    let screen = unsafe { *response.screens };
    let usable = screen.bits_per_pixel == 32
        && screen.memory_model == RGB
        && screen.masks == [8, 16, 8, 8, 8, 0]
        && screen.address.is_multiple_of(FRAME_SIZE);
    let mut screen = usable.then_some(Screen {
        address: screen.address - direct_map_offset()?,
        width: screen.width,
        height: screen.height,
        row: screen.pitch,
        size: screen.pitch * screen.height,
    })?;
    if let Some(size) = bochs::memory_size(&screen) {
        screen.size = size;
    }
    Some(screen)
}

/// Physical memory, sorted by address. Usable and bootloader regions are
/// page-aligned and overlap nothing.
pub fn memory_map() -> Option<impl Iterator<Item = &'static Region>> {
    let response = MEMORY_MAP.response()?;
    // SAFETY: Limine points `entries` at `count` valid region pointers.
    let entries = unsafe { slice::from_raw_parts(response.entries, response.count as usize) };
    Some(entries.iter().copied())
}

/// The physical and virtual address of the start of the kernel image.
pub fn kernel_address() -> Option<(u64, u64)> {
    KERNEL_ADDRESS.response().map(|r| (r.physical, r.virtual_))
}

/// The files loaded with the kernel, as names and contents. The contents are not
/// in bootloader memory, so they stay valid.
///
/// The kernel's own page tables only map them once `memory::init` has done so.
pub fn modules() -> impl Iterator<Item = (&'static str, &'static [u8])> {
    let files: &[&File] = match MODULES.response() {
        // SAFETY: Limine points `files` at `count` valid file pointers.
        Some(r) if r.count > 0 => unsafe { slice::from_raw_parts(r.files, r.count as usize) },
        _ => &[],
    };
    files.iter().map(|file| {
        // SAFETY: the protocol guarantees a 0-terminated name, and that the
        // file is `size` bytes at `address`.
        let (name, contents) = unsafe {
            (
                CStr::from_ptr(file.name),
                slice::from_raw_parts(file.address, file.size as usize),
            )
        };
        (name.to_str().unwrap_or("?"), contents)
    })
}

/// The kernel command line, if Limine passed one that is valid UTF-8.
///
/// Like every response, it lives in bootloader memory, so nothing may keep it
/// once the kernel starts reusing that memory.
pub fn cmdline() -> Option<&'static str> {
    let text = CMDLINE.response()?.cmdline;
    if text.is_null() {
        return None;
    }
    // SAFETY: the protocol guarantees a 0-terminated string.
    unsafe { CStr::from_ptr(text) }.to_str().ok()
}
