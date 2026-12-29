//! Tests that run inside the booted kernel, picked with `test=<name>` on the
//! kernel command line. `xtask` checks the serial output and exit code.

use crate::{println, qemu, timer, trap};
use core::arch::asm;

pub fn run(name: &str) -> ! {
    match name {
        "boot" => {}
        "format" => println!("dec={} hex={:#x} str={}", -42, 0xdead_beef_u32, "ok"),
        "panic" => panic!("deliberate test panic"),
        "nested-panic" => panic!("{}", PanicsWhenPrinted),
        "breakpoint" => breakpoint(),
        "timer" => timer_rate(),
        "invalid-opcode" => {
            // SAFETY: ud2 only raises the exception under test.
            unsafe { asm!("ud2") }
        }
        "page-fault" => {
            // SAFETY: not sound, on purpose. The address is unmapped, so the
            // read faults and the kernel panics before using the value.
            unsafe { asm!("mov {0}, [{0}]", inout(reg) UNMAPPED => _) }
        }
        "protection-fault" => {
            // SAFETY: selector 0x50 is past the end of the GDT, so this only
            // raises the exception under test, with 0x50 as its error code.
            unsafe { asm!("mov ds, {0:x}", in(reg) 0x50) }
        }
        "double-fault" => {
            // With an unusable stack, the CPU can't deliver the page fault, so
            // it raises a double fault, which has its own stack.
            // SAFETY: never returns to code that needs the old stack.
            unsafe { asm!("mov rsp, {}", "push 0", "ud2", in(reg) UNMAPPED, options(noreturn)) }
        }
        _ => panic!("unknown test {name:?}"),
    }
    println!("test {name}: ok");
    qemu::exit(qemu::ExitCode::Success)
}

/// An address nothing maps.
const UNMAPPED: u64 = 0x1234_5000;

/// A trap must return to the next instruction with every register intact.
fn breakpoint() {
    const SEED: u64 = 0x0101_0101_0101_0101;
    let mut wrong: u64;
    // SAFETY: the block restores rbx and rbp, and declares the rest.
    unsafe {
        asm!(
            "push rbx",
            "push rbp",
            // Give each register its own multiple of the seed.
            "mov rbx, rax",
            "lea rcx, [rbx + rax]",
            "lea rdx, [rcx + rax]",
            "lea rsi, [rdx + rax]",
            "lea rdi, [rsi + rax]",
            "lea rbp, [rdi + rax]",
            "lea r8, [rbp + rax]",
            "lea r9, [r8 + rax]",
            "lea r10, [r9 + rax]",
            "lea r11, [r10 + rax]",
            "lea r12, [r11 + rax]",
            "lea r13, [r12 + rax]",
            "lea r14, [r13 + rax]",
            "lea r15, [r14 + rax]",
            "int3",
            // Walk back down. Any register that changed leaves a bit set in r15.
            "sub r15, r14",
            "xor r15, rax",
            "sub r14, r13",
            "xor r14, rax",
            "or r15, r14",
            "sub r13, r12",
            "xor r13, rax",
            "or r15, r13",
            "sub r12, r11",
            "xor r12, rax",
            "or r15, r12",
            "sub r11, r10",
            "xor r11, rax",
            "or r15, r11",
            "sub r10, r9",
            "xor r10, rax",
            "or r15, r10",
            "sub r9, r8",
            "xor r9, rax",
            "or r15, r9",
            "sub r8, rbp",
            "xor r8, rax",
            "or r15, r8",
            "sub rbp, rdi",
            "xor rbp, rax",
            "or r15, rbp",
            "sub rdi, rsi",
            "xor rdi, rax",
            "or r15, rdi",
            "sub rsi, rdx",
            "xor rsi, rax",
            "or r15, rsi",
            "sub rdx, rcx",
            "xor rdx, rax",
            "or r15, rdx",
            "sub rcx, rbx",
            "xor rcx, rax",
            "or r15, rcx",
            "mov rcx, {seed}",
            "xor rbx, rcx",
            "or r15, rbx",
            "xor rax, rcx",
            "or r15, rax",
            "pop rbp",
            "pop rbx",
            seed = const SEED,
            inout("rax") SEED => _,
            out("rcx") _, out("rdx") _, out("rsi") _, out("rdi") _,
            out("r8") _, out("r9") _, out("r10") _, out("r11") _,
            out("r12") _, out("r13") _, out("r14") _,
            out("r15") wrong,
        );
    }
    assert_eq!(wrong, 0, "a trap changed a register");
}

/// Counts ticks over one second of the battery-backed clock.
fn timer_rate() {
    let next_second = || {
        let now = timer::clock_seconds();
        while timer::clock_seconds() == now {
            trap::wait_for_interrupt();
        }
        timer::ticks()
    };
    let start = next_second();
    let ticks = next_second() - start;
    println!("{ticks} ticks in one second");
    // A busy host can delay ticks, so leave some slack.
    assert!((80..=120).contains(&ticks), "tick rate is off");
}

struct PanicsWhenPrinted;

impl core::fmt::Display for PanicsWhenPrinted {
    fn fmt(&self, _: &mut core::fmt::Formatter) -> core::fmt::Result {
        panic!("panicked while printing a panic")
    }
}
