//! Tests that run inside the booted kernel, picked with `test=<name>` on the
//! kernel command line. `xtask` checks the serial output and exit code.

use crate::{
    memory::Memory,
    paging::{Access, MapError},
    println, qemu, timer, trap,
};
use core::arch::asm;
use kcore::frame::{FRAME_SIZE, Frame};

pub fn run(name: &str, memory: &mut Memory) -> ! {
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
        "frames" => every_frame_is_distinct(memory),
        "paging" => map_and_unmap(memory),
        "read-unmapped" => {
            map_test_page(memory, Access::ReadWrite);
            // Use the page first, so the CPU has the mapping cached.
            // SAFETY: the page is mapped. After unmapping, the read faults, on
            // purpose, and the kernel panics.
            unsafe {
                TEST_PAGE.write_volatile(1);
                memory.space.unmap(TEST_PAGE as u64);
                TEST_PAGE.read_volatile();
            }
        }
        "write-readonly" => {
            map_test_page(memory, Access::Read);
            // SAFETY: faults on purpose, and the kernel panics.
            unsafe { TEST_PAGE.write_volatile(1) }
        }
        "execute-data" => {
            map_test_page(memory, Access::ReadWrite);
            // SAFETY: faults on purpose, and the kernel panics.
            unsafe { asm!("jmp {}", in(reg) TEST_PAGE, options(noreturn)) }
        }
        "write-code" => {
            let code = breakpoint as fn() as *mut u8;
            println!("code at {code:p}");
            // SAFETY: faults on purpose, and the kernel panics.
            unsafe { code.write_volatile(0) }
        }
        _ => panic!("unknown test {name:?}"),
    }
    println!("test {name}: ok");
    qemu::exit(qemu::ExitCode::Success)
}

/// An address nothing maps.
const UNMAPPED: u64 = 0x1234_5000;

/// A page no other mapping uses.
const TEST_PAGE: *mut u64 = 0xffff_fe00_0000_0000 as *mut u64;

fn map_test_page(memory: &mut Memory, access: Access) -> Frame {
    let frame = memory.frames.allocate().expect("no free frames");
    // SAFETY: the page is unused and the frame was free.
    unsafe {
        memory
            .space
            .map(&mut memory.frames, TEST_PAGE as u64, frame, access)
    }
    .expect("mapping the test page");
    frame
}

/// Takes all free memory and writes to every frame. If two frames overlapped,
/// or one was in use, a marker would be wrong or the kernel would crash.
fn every_frame_is_distinct(memory: &mut Memory) {
    let free = memory.frames.count_free();
    // Each frame holds its own address and the address of the one before it.
    let mut last = 0u64;
    let mut taken = 0;
    while let Some(frame) = memory.frames.allocate() {
        let words = memory.direct_map.pointer::<[u64; 2]>(frame);
        // SAFETY: the frame was free, and the direct map covers it.
        unsafe { words.write_volatile([frame.address(), last]) };
        last = frame.address();
        taken += 1;
    }
    assert_eq!(taken, free);

    while last != 0 {
        let frame = Frame::containing(last);
        let words = memory.direct_map.pointer::<[u64; 2]>(frame);
        // SAFETY: as above.
        let [own, previous] = unsafe { words.read_volatile() };
        assert_eq!(own, last, "two frames overlap");
        memory.frames.free(frame).expect("frame was allocated");
        last = previous;
        taken -= 1;
    }
    assert_eq!(taken, 0);
    assert_eq!(memory.frames.count_free(), free);
    println!("checked {free} frames");
}

fn map_and_unmap(memory: &mut Memory) {
    let frame = map_test_page(memory, Access::ReadWrite);
    let direct = memory.direct_map.pointer::<u64>(frame);
    let page = TEST_PAGE as u64;
    let second = page + FRAME_SIZE;
    // SAFETY: the test owns the frame, and only touches it through volatile
    // accesses to pages that are mapped at the time.
    unsafe {
        TEST_PAGE.write_volatile(0x1234);
        assert_eq!(direct.read_volatile(), 0x1234);

        // Two pages can share a frame.
        let frames = &mut memory.frames;
        let space = &mut memory.space;
        assert_eq!(space.map(frames, second, frame, Access::Read), Ok(()));
        direct.write_volatile(0x5678);
        assert_eq!((second as *const u64).read_volatile(), 0x5678);

        assert_eq!(
            space.map(frames, page, frame, Access::Read),
            Err(MapError::AlreadyMapped)
        );
        for bad in [page + 1, 0x0000_8000_0000_0000] {
            assert_eq!(
                space.map(frames, bad, frame, Access::Read),
                Err(MapError::BadAddress)
            );
        }

        assert_eq!(space.unmap(page), Some(frame));
        assert_eq!(space.unmap(page), None);
        assert_eq!((second as *const u64).read_volatile(), 0x5678);
        assert_eq!(space.unmap(second), Some(frame));

        // A new mapping of the same page must not show the old frame.
        let other = map_test_page(memory, Access::ReadWrite);
        assert_ne!(other, frame);
        TEST_PAGE.write_volatile(0x9abc);
        assert_eq!(direct.read_volatile(), 0x5678);
    }
}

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
