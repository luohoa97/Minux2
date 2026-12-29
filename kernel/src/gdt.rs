//! Segments and the task state segment.
//!
//! Long mode mostly ignores segmentation. The kernel needs a code segment it
//! owns, because Limine's GDT is in memory that will be reclaimed, and a TSS to
//! give double faults a stack of their own.

use core::{arch::asm, mem::size_of};

pub const KERNEL_CODE: u16 = 0x08;
const KERNEL_DATA: u16 = 0x10;
const TSS_SELECTOR: u16 = 0x18;

/// IST slot (1-based, as the IDT encodes it) that holds the double-fault stack.
pub const DOUBLE_FAULT_IST: u8 = 1;

const STACK_SIZE: usize = 16 * 1024;

#[repr(C, align(16))]
struct Stack([u8; STACK_SIZE]);

#[repr(C, packed(4))]
struct Tss {
    reserved0: u32,
    /// Stacks for entering rings 0 to 2.
    rsp: [u64; 3],
    reserved1: u64,
    ist: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    io_map_base: u16,
}

#[repr(C, packed)]
pub struct TablePointer {
    pub limit: u16,
    pub base: u64,
}

static mut DOUBLE_FAULT_STACK: Stack = Stack([0; STACK_SIZE]);

static mut TSS: Tss = Tss {
    reserved0: 0,
    rsp: [0; 3],
    reserved1: 0,
    ist: [0; 7],
    reserved2: 0,
    reserved3: 0,
    // Past the end of the segment: no I/O permission bitmap.
    io_map_base: size_of::<Tss>() as u16,
};

static mut GDT: [u64; 5] = [
    0,
    0x00af_9b00_0000_ffff, // kernel code, 64-bit
    0x00cf_9300_0000_ffff, // kernel data
    0,                     // TSS, filled in by init
    0,
];

/// Loads the GDT and TSS.
///
/// # Safety
/// Call once, with interrupts off, before anything else uses the GDT or TSS.
pub unsafe fn init() {
    let tss = &raw mut TSS;
    let gdt = &raw mut GDT;
    let stack_top = &raw const DOUBLE_FAULT_STACK as u64 + STACK_SIZE as u64;

    // SAFETY: the caller guarantees nothing else uses these statics yet. The
    // selectors match the GDT entries written here.
    unsafe {
        (*tss).ist[DOUBLE_FAULT_IST as usize - 1] = stack_top;
        [(*gdt)[3], (*gdt)[4]] = tss_descriptor(tss as u64);

        let pointer = TablePointer {
            limit: (size_of::<[u64; 5]>() - 1) as u16,
            base: gdt as u64,
        };
        asm!(
            "lgdt [{pointer}]",
            // A far return is how 64-bit code reloads CS.
            "push {code}",
            "lea {scratch}, [rip + 2f]",
            "push {scratch}",
            "retfq",
            "2:",
            "mov ss, {data:x}",
            "mov ds, {data:x}",
            "mov es, {data:x}",
            "mov fs, {null:x}",
            "mov gs, {null:x}",
            "ltr {tss:x}",
            pointer = in(reg) &raw const pointer,
            code = const KERNEL_CODE,
            data = in(reg) u32::from(KERNEL_DATA),
            null = in(reg) 0u32,
            tss = in(reg) u32::from(TSS_SELECTOR),
            scratch = out(reg) _,
        );
    }
}

/// Encodes a present, available 64-bit TSS descriptor.
fn tss_descriptor(base: u64) -> [u64; 2] {
    let limit = size_of::<Tss>() as u64 - 1;
    let low = limit | (base & 0xff_ffff) << 16 | 0x89 << 40 | (base >> 24 & 0xff) << 56;
    [low, base >> 32]
}

/// Whether an address is on the double-fault stack.
pub fn on_double_fault_stack(address: u64) -> bool {
    let start = &raw const DOUBLE_FAULT_STACK as u64;
    (start..start + STACK_SIZE as u64).contains(&address)
}
