//! Exception and interrupt entry.
//!
//! Every IDT entry points at a small asm stub that saves the registers and
//! calls [`handle`]. All entries are interrupt gates, so interrupts stay off
//! while the kernel handles a trap.

use crate::{
    gdt::{self, TablePointer},
    interrupts, println, syscall, thread, timer,
};
use core::{
    arch::{asm, global_asm},
    fmt,
    mem::size_of,
};

const EXCEPTIONS: usize = 32;
/// The 32 CPU exceptions, then the 16 lines of the legacy interrupt controller.
const VECTORS: usize = EXCEPTIONS + 16;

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

/// What the entry stub leaves on the stack, lowest address first.
#[repr(C)]
#[derive(Debug, Default)]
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
    "    jmp trap_entry",
    "    .set vector, vector + 1",
    ".endr",
    // `syscall` leaves the stack pointer alone, the return address in rcx and
    // the flags in r11. With one CPU, plain statics can hold the stack pointers.
    // Interrupts are off, and traps that can't be turned off have their own
    // stack, so nothing pushes onto the user stack in ring 0.
    ".balign 16",
    ".global syscall_entry",
    "syscall_entry:",
    "mov [rip + {user_stack}], rsp",
    "mov rsp, [rip + {kernel_stack}]",
    "push {user_data}",
    "push [rip + {user_stack}]",
    "push r11",
    "push {user_code}",
    "push rcx",
    "push 0", // no error code
    "push {syscall}",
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
    user_stack = sym USER_STACK,
    kernel_stack = sym KERNEL_STACK,
    user_data = const gdt::USER_DATA,
    user_code = const gdt::USER_CODE,
    syscall = const SYSCALL,
);

/// Where the syscall entry parks the user stack pointer for a few instructions.
static mut USER_STACK: u64 = 0;
/// Top of the current thread's kernel stack.
static mut KERNEL_STACK: u64 = 0;

/// Sets the kernel stack that the current thread's syscalls and traps use.
pub fn set_kernel_stack(top: u64) {
    gdt::set_trap_stack(top);
    // SAFETY: only the syscall entry reads this, and it can't run meanwhile.
    unsafe { KERNEL_STACK = top };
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

/// Points the CPU at the trap stubs.
///
/// # Safety
/// Call once, with interrupts off, after [`gdt::init`].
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
        let pointer = TablePointer {
            limit: (size_of::<[Gate; VECTORS]>() - 1) as u16,
            base: idt as u64,
        };
        asm!("lidt [{}]", in(reg) &raw const pointer, options(readonly, nostack, preserves_flags));
    }
}

extern "C" fn handle(frame: *mut TrapFrame) {
    // SAFETY: the entry code passes the frame it just pushed.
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
            timer::on_interrupt();
            thread::wake_late(timer::ticks());
            // The interrupted thread resumes here, with its registers in
            // `frame`, once every other ready thread has had a turn.
            thread::yield_now();
        }
        // Programs can't have these lines, so these are glitches. The
        // controller expects no acknowledgement for a spurious interrupt,
        // except that the primary did see the secondary's line.
        SPURIOUS_PRIMARY => {}
        SPURIOUS_SECONDARY => interrupts::end(0),
        vector @ FIRST_LINE..=LAST_LINE => {
            interrupts::on_interrupt((vector - FIRST_LINE) as u16);
        }
        NON_MASKABLE | DOUBLE_FAULT | MACHINE_CHECK => fatal(frame),
        // The program did something it may not. That's its problem alone.
        vector if from_user => {
            let address = (vector == PAGE_FAULT).then(fault_address);
            thread::exit(thread::ExitStatus::Killed(Fault {
                vector,
                error: frame.error,
                address,
            }))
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
/// the only place the kernel turns interrupts on.
pub fn wait_for_interrupt() {
    // SAFETY: the IDT is loaded before the kernel first waits. `sti` takes
    // effect after the next instruction, so no interrupt slips in before `hlt`.
    unsafe { asm!("sti", "hlt", "cli", options(nostack)) };
}
