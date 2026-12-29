//! Segments and the task state segment.
//!
//! Long mode mostly ignores segmentation. The kernel needs a code segment it
//! owns, because Limine's GDT is in memory that will be reclaimed, and a TSS to
//! give double faults a stack of their own. Each CPU has its own TSS, and the GDT has
//! an entry for each. Which one a CPU loaded also says which CPU it is.

use crate::smp::MAX_CPUS;

use core::{arch::asm, mem::size_of};

pub const KERNEL_CODE: u16 = 0x08;
const KERNEL_DATA: u16 = 0x10;
/// User selectors ask for ring 3.
pub const USER_DATA: u16 = 0x18 | 3;
pub const USER_CODE: u16 = 0x20 | 3;
/// The first CPU's. The others follow.
const TSS_SELECTOR: u16 = 0x28;
const TSS_ENTRY_SIZE: u16 = 16;

/// IST slot (1-based, as the IDT encodes it) of the stack for traps that can
/// strike when the current stack is unusable.
pub const EMERGENCY_IST: u8 = 1;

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

static mut EMERGENCY_STACKS: [Stack; MAX_CPUS] = [const { Stack([0; STACK_SIZE]) }; MAX_CPUS];

const EMPTY_TSS: Tss = Tss {
    reserved0: 0,
    rsp: [0; 3],
    reserved1: 0,
    ist: [0; 7],
    reserved2: 0,
    reserved3: 0,
    // Past the end of the segment: no I/O permission bitmap.
    io_map_base: size_of::<Tss>() as u16,
};

static mut TSS: [Tss; MAX_CPUS] = [EMPTY_TSS; MAX_CPUS];

const SEGMENTS: usize = 5;
const ENTRIES: usize = SEGMENTS + 2 * MAX_CPUS;

static mut GDT: [u64; ENTRIES] = {
    let mut gdt = [0; ENTRIES];
    gdt[1] = 0x00af_9b00_0000_ffff; // kernel code, 64-bit
    gdt[2] = 0x00cf_9300_0000_ffff; // kernel data
    gdt[3] = 0x00cf_f300_0000_ffff; // user data
    gdt[4] = 0x00af_fb00_0000_ffff; // user code, 64-bit
    gdt // `init` fills in the TSSs.
};

/// Loads the GDT and the TSS of this CPU, which gets this number.
///
/// # Safety
/// Call once on each CPU, with a number of its own below [`MAX_CPUS`], with interrupts
/// off, before anything else uses the GDT or TSS there.
pub unsafe fn init(cpu: usize) {
    let tss = (&raw mut TSS).cast::<Tss>().wrapping_add(cpu);
    let gdt = &raw mut GDT;
    let stack_top = &raw const EMERGENCY_STACKS as u64 + ((cpu + 1) * STACK_SIZE) as u64;
    let entry = SEGMENTS + 2 * cpu;

    // SAFETY: the caller guarantees nothing else uses this CPU's parts yet, and
    // the CPUs that already loaded the GDT don't use this entry. The selectors match the GDT entries written here.
    unsafe {
        (*tss).ist[EMERGENCY_IST as usize - 1] = stack_top;
        [(*gdt)[entry], (*gdt)[entry + 1]] = tss_descriptor(tss as u64);

        let pointer = TablePointer {
            limit: (size_of::<[u64; ENTRIES]>() - 1) as u16,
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
            tss = in(reg) u32::from(TSS_SELECTOR) + cpu as u32 * u32::from(TSS_ENTRY_SIZE),
            scratch = out(reg) _,
        );
    }
}

/// The number of this CPU.
pub fn cpu() -> usize {
    let selector: u16;
    // SAFETY: this only reads the selector of the TSS.
    unsafe {
        asm!("str {:x}", out(reg) selector, options(nomem, nostack, preserves_flags));
    }
    usize::from(selector.wrapping_sub(TSS_SELECTOR) / TSS_ENTRY_SIZE)
}

/// Sets the stack this CPU switches to when a trap interrupts userspace.
pub fn set_trap_stack(top: u64) {
    let cpu = cpu();
    assert!(cpu < MAX_CPUS);
    let tss = (&raw mut TSS).cast::<Tss>().wrapping_add(cpu);
    // SAFETY: the kernel runs with interrupts off, so the CPU isn't reading
    // this, and no other CPU uses it. The write goes through a place, since the field isn't aligned.
    unsafe { (*tss).rsp[0] = top };
}

/// Encodes a present, available 64-bit TSS descriptor.
fn tss_descriptor(base: u64) -> [u64; 2] {
    let limit = size_of::<Tss>() as u64 - 1;
    let low = limit | (base & 0xff_ffff) << 16 | 0x89 << 40 | (base >> 24 & 0xff) << 56;
    [low, base >> 32]
}

/// Whether an address is on an emergency stack.
pub fn on_emergency_stack(address: u64) -> bool {
    let start = &raw const EMERGENCY_STACKS as u64;
    (start..start + (MAX_CPUS * STACK_SIZE) as u64).contains(&address)
}
