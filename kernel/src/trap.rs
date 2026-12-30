//! Exception and interrupt entry.
//!
//! Every IDT entry points at a small asm stub that saves the registers and
//! calls [`handle`]. All entries are interrupt gates, so interrupts stay off
//! while the kernel handles a trap.

use crate::{
    apic, cpu,
    gdt::{self, TablePointer},
    interrupts, println,
    smp::{self, MAX_CPUS},
    syscall, thread, timer,
};
use core::{
    arch::{asm, global_asm},
    fmt,
    mem::{offset_of, size_of},
    sync::atomic::{AtomicU64, Ordering},
};

const EXCEPTIONS: usize = 32;
/// The 32 CPU exceptions, the 16 lines of the legacy interrupt controller, and what CPUs
/// send each other.
const VECTORS: usize = EXCEPTIONS + 32;

const NON_MASKABLE: u64 = 2;
const BREAKPOINT: u64 = 3;
const DOUBLE_FAULT: u64 = 8;
const PAGE_FAULT: u64 = 14;
const MACHINE_CHECK: u64 = 18;
pub const IRQ_BASE: u8 = EXCEPTIONS as u8;
const TIMER: u64 = IRQ_BASE as u64;
/// Not a CPU vector. The syscall entry stores it so that both paths share a frame.
const SYSCALL: u64 = 0x100;
const FIRST_LINE: u64 = IRQ_BASE as u64;
const LAST_LINE: u64 = FIRST_LINE + 15;
const SPURIOUS_PRIMARY: u64 = FIRST_LINE + 7;
const SPURIOUS_SECONDARY: u64 = LAST_LINE;
/// Another CPU wants something, see [`smp::answer`].
pub const ATTENTION: u8 = 48;
/// This CPU should look at which threads are ready.
pub const RESCHEDULE: u8 = 49;
/// A glitch of the CPU's own interrupt controller. Older ones need the low four bits.
const SPURIOUS: u8 = 63;
const FROM_CPU: u64 = ATTENTION as u64;
const TO_SCHEDULE: u64 = RESCHEDULE as u64;
const SPURIOUS_LOCAL: u64 = SPURIOUS as u64;

/// What the entry stub leaves on the stack, lowest address first.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct TrapFrame {
    pub r15: u64,
    pub r14: u64,
    pub r13: u64,
    pub r12: u64,
    pub r11: u64,
    pub r10: u64,
    pub r9: u64,
    pub r8: u64,
    pub rbp: u64,
    pub rdi: u64,
    pub rsi: u64,
    pub rdx: u64,
    pub rcx: u64,
    pub rbx: u64,
    pub rax: u64,
    pub vector: u64,
    /// Zero for vectors where the CPU pushes no error code.
    pub error: u64,
    pub rip: u64,
    pub cs: u64,
    pub rflags: u64,
    pub rsp: u64,
    pub ss: u64,
}

// The stubs are 16 bytes apart, so stub N is at trap_stubs + 16 * N.
//
// The CPU aligns the stack to 16 bytes and pushes 5 words, 6 with an error
// code. The stub evens that out to 7, and 15 registers make 22 words, so the
// stack is aligned again at the call.
//
// A program can set the AC flag, which lets the kernel touch user pages in spite of SMAP.
// `syscall` clears that flag, but interrupts and faults don't. `clac` would, but only on
// CPUs with SMAP.
global_asm!(
    // Vectors where the CPU pushes an error code.
    ".set ERROR_CODES, (1<<8)|(1<<10)|(1<<11)|(1<<12)|(1<<13)|(1<<14)|(1<<17)|(1<<21)|(1<<29)|(1<<30)",
    ".balign 16",
    ".global trap_stubs",
    "trap_stubs:",
    ".set vector, 0",
    ".rept {vectors}",
    "    .balign 16",
    "    .if (vector >= 32) || (((ERROR_CODES >> vector) & 1) == 0)",
    "        push 0",
    "    .endif",
    "    .byte 0x6a, vector", // push imm8
    "    jmp interrupt_entry",
    "    .set vector, vector + 1",
    ".endr",
    // `syscall` leaves the stack pointer alone, the return address in rcx and
    // the flags in r11. There is no free register, so `gs` leads to this CPU's
    // `Stacks` for a moment. The rest of the kernel doesn't use it.
    // Interrupts are off, and traps that can't be turned off have their own
    // stack, so nothing pushes onto the user stack in ring 0.
    ".balign 16",
    ".global syscall_entry",
    "syscall_entry:",
    "swapgs",
    "mov gs:[{user_stack}], rsp",
    "mov rsp, gs:[{kernel_stack}]",
    "push {user_data}",
    "push gs:[{user_stack}]",
    "swapgs",
    "push r11",
    "push {user_code}",
    "push rcx",
    "push 0", // no error code
    "push {syscall}",
    "jmp trap_entry",
    "interrupt_entry:",
    "pushfq",
    "and qword ptr [rsp], {without_ac}",
    "popfq",
    "trap_entry:",
    "push rax",
    "push rbx",
    "push rcx",
    "push rdx",
    "push rsi",
    "push rdi",
    "push rbp",
    "push r8",
    "push r9",
    "push r10",
    "push r11",
    "push r12",
    "push r13",
    "push r14",
    "push r15",
    "cld",
    "mov rdi, rsp",
    "call {handle}",
    ".global trap_return",
    "trap_return:",
    "pop r15",
    "pop r14",
    "pop r13",
    "pop r12",
    "pop r11",
    "pop r10",
    "pop r9",
    "pop r8",
    "pop rbp",
    "pop rdi",
    "pop rsi",
    "pop rdx",
    "pop rcx",
    "pop rbx",
    "pop rax",
    "add rsp, 16", // vector and error code
    "iretq",
    vectors = const VECTORS,
    handle = sym handle,
    user_stack = const offset_of!(Stacks, user),
    kernel_stack = const offset_of!(Stacks, kernel),
    user_data = const gdt::USER_DATA,
    user_code = const gdt::USER_CODE,
    syscall = const SYSCALL,
    without_ac = const !cpu::ALIGNMENT_CHECK as i32,
);

/// What the syscall entry needs, for each CPU.
#[derive(Clone, Copy)]
struct Stacks {
    /// Where it parks the user stack pointer for a few instructions.
    user: u64,
    /// Top of the current thread's kernel stack.
    kernel: u64,
}

static mut STACKS: [Stacks; MAX_CPUS] = [Stacks { user: 0, kernel: 0 }; MAX_CPUS];

/// Sets the kernel stack that the current thread's syscalls and traps use.
pub fn set_kernel_stack(top: u64) {
    gdt::set_trap_stack(top);
    // SAFETY: only this CPU's syscall entry reads this, and it can't run meanwhile.
    unsafe { STACKS[smp::this_cpu()].kernel = top };
}

/// The address the CPU jumps to for the `syscall` instruction.
pub fn syscall_entry() -> u64 {
    &raw const SYSCALL_ENTRY as u64
}

/// Leaves the kernel with the registers in `frame`.
///
/// # Safety
/// The frame must describe userspace that is ready to run, with the thread's
/// address space active.
pub unsafe fn enter_user(frame: &TrapFrame) -> ! {
    // SAFETY: the return path only pops the frame. The kernel stack below it is
    // abandoned, and the next trap starts from the top again.
    unsafe {
        asm!("mov rsp, {}", "jmp trap_return", in(reg) &raw const *frame, options(noreturn));
    }
}

unsafe extern "C" {
    #[link_name = "trap_stubs"]
    static TRAP_STUBS: u8;
    #[link_name = "syscall_entry"]
    static SYSCALL_ENTRY: u8;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Gate {
    low: u64,
    high: u64,
}

impl Gate {
    const MISSING: Self = Self { low: 0, high: 0 };

    /// A present, ring 0 interrupt gate. `ist` 0 keeps the current stack.
    fn new(handler: u64, ist: u8) -> Self {
        Self {
            low: handler & 0xffff
                | u64::from(gdt::KERNEL_CODE) << 16
                | u64::from(ist) << 32
                | 0x8e << 40
                | (handler >> 16 & 0xffff) << 48,
            high: handler >> 32,
        }
    }
}

static mut IDT: [Gate; VECTORS] = [Gate::MISSING; VECTORS];

/// Fills in the IDT, which all CPUs share.
///
/// # Safety
/// Call once, before [`init_cpu`].
pub unsafe fn init() {
    let idt = &raw mut IDT;
    let stubs = &raw const TRAP_STUBS as u64;
    // SAFETY: the caller guarantees nothing else uses the IDT yet, and every
    // gate points at a stub that saves and restores all registers.
    unsafe {
        for vector in 0..VECTORS {
            // These can't be turned off, so they can hit the syscall entry while
            // it is still on the user's stack.
            let ist = match vector as u64 {
                NON_MASKABLE | DOUBLE_FAULT | MACHINE_CHECK => gdt::EMERGENCY_IST,
                _ => 0,
            };
            (*idt)[vector] = Gate::new(stubs + 16 * vector as u64, ist);
        }
    }
}

/// Points this CPU at the trap stubs.
///
/// # Safety
/// Call once on each CPU, with its number and with interrupts off, after [`init`] and
/// [`gdt::init`].
pub unsafe fn init_cpu(cpu: usize) {
    let idt = &raw const IDT;
    let stacks = (&raw const STACKS).cast::<Stacks>().wrapping_add(cpu);
    // SAFETY: the IDT is complete, and `gs` leads to a place that only this CPU uses.
    unsafe {
        cpu::set_kernel_gs(stacks as u64);
        let pointer = TablePointer {
            limit: (size_of::<[Gate; VECTORS]>() - 1) as u16,
            base: idt as u64,
        };
        asm!("lidt [{}]", in(reg) &raw const pointer, options(readonly, nostack, preserves_flags));
    }
}

/// Lets other CPUs interrupt this one. They need [`apic::init`] first.
pub fn accept_interrupts() {
    // SAFETY: the IDT has gates for all vectors below `VECTORS`.
    unsafe { apic::start(SPURIOUS) };
}

extern "C" fn handle(frame: *mut TrapFrame) {
    // SAFETY: the entry code passes the frame it just pushed.
    let (vector, from_user) = unsafe { ((*frame).vector, (*frame).cs & 3 == 3) };
    match vector {
        // These don't need the lock. The CPU that sent the first one has it, and waits.
        FROM_CPU => {
            apic::end();
            return smp::answer();
        }
        SPURIOUS_LOCAL => return,
        TO_SCHEDULE => {
            // Right away, because this thread may not run again for a while.
            apic::end();
            // Without a program, the CPU was waiting for this, and looks by itself now.
            if !from_user {
                return;
            }
        }
        // SAFETY: nothing else uses the frame, and this doesn't return.
        NON_MASKABLE | DOUBLE_FAULT | MACHINE_CHECK => fatal(unsafe { &*frame }),
        _ => {}
    }
    // Kernel code has the lock, except where it waits for an interrupt.
    let enters = !smp::has_lock();
    if enters {
        let unhandled = &UNHANDLED[smp::this_cpu()];
        let is_interrupt = (FIRST_LINE..=LAST_LINE).contains(&vector);
        unhandled.store(if is_interrupt { vector } else { 0 }, Ordering::Relaxed);
        smp::acquire();
        unhandled.store(0, Ordering::Relaxed);
    }
    handle_locked(frame);
    if enters {
        smp::release();
    }
}

/// The device interrupt with which each CPU waits for the lock, or 0. It must be handled
/// even if the thread that it interrupted goes away meanwhile.
static UNHANDLED: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];

/// Handles the interrupt that this CPU had when it lost its thread, if any.
pub fn finish_interrupt() {
    match UNHANDLED[smp::this_cpu()].swap(0, Ordering::Relaxed) {
        0 => {}
        vector => on_interrupt(vector),
    }
}

/// Handles a device's interrupt. Doesn't switch threads.
fn on_interrupt(vector: u64) {
    match vector {
        TIMER => {
            timer::on_interrupt();
            thread::wake_late(timer::ticks());
            // Only this CPU has a timer.
            thread::preempt_others();
        }
        // Programs can't have these lines, so these are glitches. The
        // controller expects no acknowledgement for a spurious interrupt,
        // except that the primary did see the secondary's line.
        SPURIOUS_PRIMARY => {}
        SPURIOUS_SECONDARY => interrupts::end(0),
        _ => interrupts::on_interrupt((vector - FIRST_LINE) as u16),
    }
}

fn handle_locked(frame: *mut TrapFrame) {
    // SAFETY: as in `handle`.
    if unsafe { (*frame).vector } == SYSCALL {
        // No reference here: while this thread is blocked in IPC, the thread
        // that answers it writes to the frame.
        return syscall::handle(frame);
    }
    // SAFETY: as above, and nothing else uses the frame of any other trap.
    let frame = unsafe { &mut *frame };
    let from_user = frame.cs & 3 == 3;
    match frame.vector {
        BREAKPOINT if !from_user => println!("breakpoint at {:#x}", frame.rip),
        TIMER => {
            on_interrupt(TIMER);
            // The interrupted thread resumes here, with its registers in
            // `frame`, once it's its turn again.
            thread::reschedule();
        }
        vector @ FIRST_LINE..=LAST_LINE => on_interrupt(vector),
        TO_SCHEDULE => thread::reschedule(),
        // The program did something it may not, or touched memory that it only gets then.
        // That's its problem alone.
        vector if from_user => {
            let address = (vector == PAGE_FAULT).then(fault_address);
            let fault = Fault {
                vector,
                error: frame.error,
                address,
            };
            if !thread::fill_view(fault) && !thread::handle_fault(frame, fault) {
                thread::exit(thread::ExitStatus::Killed(fault));
            }
        }
        _ => fatal(frame),
    }
}

/// Why the kernel ended a program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fault {
    pub vector: u64,
    pub error: u64,
    /// What a page fault tried to access.
    pub address: Option<u64>,
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{} (error {:#x})", name(self.vector), self.error)?;
        match self.address {
            Some(address) => write!(f, " at address {address:#x}"),
            None => Ok(()),
        }
    }
}

fn fatal(frame: &TrapFrame) -> ! {
    let vector = frame.vector;
    if vector == DOUBLE_FAULT && gdt::on_emergency_stack(&raw const *frame as u64) {
        println!("running on the emergency stack");
    }
    // A double fault usually starts as a page fault that had no stack to run on.
    if matches!(vector, PAGE_FAULT | DOUBLE_FAULT) {
        let address = fault_address();
        println!("faulting address {address:#x}");
        if let Some(owner) = thread::guard_page_owner(address) {
            println!("thread {owner} overflowed its stack");
        }
    }
    panic!(
        "{} (vector {vector}, error {:#x}) at {:#x}\n{frame:#x?}",
        name(vector),
        frame.error,
        frame.rip,
    );
}

fn fault_address() -> u64 {
    let address: u64;
    // SAFETY: reading CR2 has no side effects.
    unsafe { asm!("mov {}, cr2", out(reg) address, options(nomem, nostack, preserves_flags)) };
    address
}

fn name(vector: u64) -> &'static str {
    match vector {
        0 => "divide error",
        1 => "debug exception",
        NON_MASKABLE => "non-maskable interrupt",
        BREAKPOINT => "breakpoint",
        4 => "overflow",
        5 => "bound range exceeded",
        6 => "invalid opcode",
        7 => "device not available",
        DOUBLE_FAULT => "double fault",
        10 => "invalid TSS",
        11 => "segment not present",
        12 => "stack segment fault",
        13 => "general protection fault",
        PAGE_FAULT => "page fault",
        16 => "x87 floating-point error",
        17 => "alignment check",
        MACHINE_CHECK => "machine check",
        19 => "SIMD floating-point error",
        20 => "virtualization exception",
        21 => "control protection exception",
        _ => "unexpected trap",
    }
}

/// Sleeps until one interrupt has been handled. Outside the self-tests, this is
/// the only place the kernel turns interrupts on, and it doesn't have the lock then.
pub fn wait_for_interrupt() {
    // SAFETY: the IDT is loaded before the kernel first waits. `sti` takes
    // effect after the next instruction, so no interrupt slips in before `hlt`.
    unsafe { asm!("sti", "hlt", "cli", options(nostack)) };
}
