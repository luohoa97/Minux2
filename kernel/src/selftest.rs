//! Tests that run inside the booted kernel, picked with `test=<name>` on the
//! kernel command line. `xtask` checks the serial output and exit code.

use crate::{
    memory::Memory,
    println, qemu,
    thread::{self, MAX_THREADS, SpawnError},
    timer, trap,
};
use core::{
    arch::asm,
    hint::black_box,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use kcore::{
    frame::{FRAME_SIZE, Frame},
    paging::{KernelAccess, MapError},
};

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
            map_test_page(memory, KernelAccess::ReadWrite);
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
            map_test_page(memory, KernelAccess::Read);
            // SAFETY: faults on purpose, and the kernel panics.
            unsafe { TEST_PAGE.write_volatile(1) }
        }
        "execute-data" => {
            map_test_page(memory, KernelAccess::ReadWrite);
            // SAFETY: faults on purpose, and the kernel panics.
            unsafe { asm!("jmp {}", in(reg) TEST_PAGE, options(noreturn)) }
        }
        "write-code" => {
            let code = breakpoint as fn() as *mut u8;
            println!("code at {code:p}");
            // SAFETY: faults on purpose, and the kernel panics.
            unsafe { code.write_volatile(0) }
        }
        "yield" => threads_take_turns(memory),
        "preempt" => busy_threads_share_the_cpu(memory),
        "thread-reuse" => exited_threads_are_reused(memory),
        "stack-overflow" => {
            thread::spawn(memory, overflow, 0).expect("spawning");
            thread::yield_now();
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

fn map_test_page(memory: &mut Memory, access: KernelAccess) -> Frame {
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
    let frame = map_test_page(memory, KernelAccess::ReadWrite);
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
        assert_eq!(space.map(frames, second, frame, KernelAccess::Read), Ok(()));
        direct.write_volatile(0x5678);
        assert_eq!((second as *const u64).read_volatile(), 0x5678);

        assert_eq!(
            space.map(frames, page, frame, KernelAccess::Read),
            Err(MapError::AlreadyMapped)
        );
        for bad in [page + 1, 0x0000_8000_0000_0000] {
            assert_eq!(
                space.map(frames, bad, frame, KernelAccess::Read),
                Err(MapError::BadAddress)
            );
        }

        assert_eq!(space.unmap(page), Some(frame));
        assert_eq!(space.unmap(page), None);
        assert_eq!((second as *const u64).read_volatile(), 0x5678);
        assert_eq!(space.unmap(second), Some(frame));

        // A new mapping of the same page must not show the old frame.
        let other = map_test_page(memory, KernelAccess::ReadWrite);
        assert_ne!(other, frame);
        TEST_PAGE.write_volatile(0x9abc);
        assert_eq!(direct.read_volatile(), 0x5678);
    }
}

/// Which thread ran in each turn, one decimal digit per turn.
static TURNS: AtomicU64 = AtomicU64::new(0);

/// Threads that yield must take turns in order, and each must find the registers it
/// is entitled to keep unchanged.
fn threads_take_turns(memory: &mut Memory) {
    extern "C" fn worker(id: usize) {
        for _ in 0..3 {
            let turns = TURNS.load(Ordering::Relaxed);
            TURNS.store(turns * 10 + id as u64, Ordering::Relaxed);
            yield_and_check_registers(id as u64 * 0x0101_0101_0101_0101);
        }
    }
    for id in 1..=3 {
        thread::spawn(memory, worker, id).expect("spawning");
    }
    for _ in 0..4 {
        yield_and_check_registers(0x7777_7777_7777_7777);
    }
    assert_eq!(TURNS.load(Ordering::Relaxed), 123_123_123);
}

fn yield_and_check_registers(seed: u64) {
    let wrong: u64;
    // SAFETY: the block restores rbx and rbp and declares everything else.
    unsafe {
        asm!(
            "push rbx",
            "push rbp",
            "mov rbx, r12",
            "lea rbp, [r12 + 1]",
            "lea r13, [r12 + 2]",
            "lea r14, [r12 + 3]",
            "lea r15, [r12 + 4]",
            "push r12",
            "push r12", // keeps the stack aligned
            "call {yield_now}",
            "pop rax",
            "pop rax",
            // Any register that changed leaves a bit set in rax.
            "xor r12, rax",
            "xor rbx, rax",
            "sub rbp, 1",
            "xor rbp, rax",
            "sub r13, 2",
            "xor r13, rax",
            "sub r14, 3",
            "xor r14, rax",
            "sub r15, 4",
            "xor r15, rax",
            "mov rax, r12",
            "or rax, rbx",
            "or rax, rbp",
            "or rax, r13",
            "or rax, r14",
            "or rax, r15",
            "pop rbp",
            "pop rbx",
            yield_now = sym thread::yield_now,
            inout("r12") seed => _,
            out("r13") _, out("r14") _, out("r15") _,
            lateout("rax") wrong,
            clobber_abi("C"),
        );
    }
    assert_eq!(wrong, 0, "a switch changed a register");
}

/// What a busy thread shares with the test. The asm below uses the offsets.
#[repr(C)]
struct Busy {
    rounds: AtomicU64,
    seed: u64,
    corrupted: AtomicBool,
}

/// Two threads that never yield must both make progress, and neither may see
/// the other's registers.
fn busy_threads_share_the_cpu(memory: &mut Memory) {
    const fn busy(seed: u64) -> Busy {
        Busy {
            rounds: AtomicU64::new(0),
            seed,
            corrupted: AtomicBool::new(false),
        }
    }
    static THREADS: [Busy; 2] = [busy(0x1111_1111_1111_1111), busy(0x2222_2222_2222_2222)];

    extern "C" fn spin(id: usize) {
        let shared = &raw const THREADS[id];
        // SAFETY: never returns, so it may use every register. It only writes
        // to the atomics in `shared`.
        unsafe {
            asm!(
                "mov rax, [rdi + 8]",
                "mov rbx, rax", "mov rcx, rax", "mov rdx, rax", "mov rsi, rax",
                "mov rbp, rax", "mov r8, rax", "mov r9, rax", "mov r10, rax",
                "mov r11, rax", "mov r12, rax", "mov r13, rax", "mov r14, rax",
                "mov r15, rax",
                "sti",
                "2:",
                "inc qword ptr [rdi]",
                "cmp rax, [rdi + 8]", "jne 3f",
                "cmp rbx, rax", "jne 3f",
                "cmp rcx, rax", "jne 3f",
                "cmp rdx, rax", "jne 3f",
                "cmp rsi, rax", "jne 3f",
                "cmp rbp, rax", "jne 3f",
                "cmp r8, rax", "jne 3f",
                "cmp r9, rax", "jne 3f",
                "cmp r10, rax", "jne 3f",
                "cmp r11, rax", "jne 3f",
                "cmp r12, rax", "jne 3f",
                "cmp r13, rax", "jne 3f",
                "cmp r14, rax", "jne 3f",
                "cmp r15, rax", "jne 3f",
                "jmp 2b",
                "3:",
                "mov byte ptr [rdi + 16], 1",
                "jmp 3b",
                in("rdi") shared,
                options(noreturn),
            )
        }
    }

    for id in 0..THREADS.len() {
        thread::spawn(memory, spin, id).expect("spawning");
    }
    let mut before = [0; 2];
    for period in 0..5 {
        let end = timer::ticks() + 20;
        while timer::ticks() < end {
            trap::wait_for_interrupt();
        }
        let now = [0, 1].map(|id| THREADS[id].rounds.load(Ordering::Relaxed));
        println!(
            "period {period}: {} and {} rounds",
            now[0] - before[0],
            now[1] - before[1]
        );
        assert!(
            now[0] > before[0] && now[1] > before[1],
            "a thread is stuck"
        );
        before = now;
    }
    for busy in &THREADS {
        assert!(
            !busy.corrupted.load(Ordering::Relaxed),
            "a register changed"
        );
    }
}

/// Threads that finish must not leak memory or slots.
fn exited_threads_are_reused(memory: &mut Memory) {
    static FINISHED: AtomicU64 = AtomicU64::new(0);
    extern "C" fn finish(_: usize) {
        FINISHED.fetch_add(1, Ordering::Relaxed);
    }
    // The main thread has one slot.
    const OTHERS: usize = MAX_THREADS - 1;
    let mut free = None;
    for round in 1..=100 {
        for _ in 0..OTHERS {
            thread::spawn(memory, finish, 0).expect("spawning");
        }
        assert_eq!(
            thread::spawn(memory, finish, 0),
            Err(SpawnError::TooManyThreads)
        );
        thread::yield_now();
        assert_eq!(FINISHED.load(Ordering::Relaxed), round * OTHERS as u64);
        // Only the first round needs memory, for the stacks.
        let now = memory.frames.count_free();
        assert_eq!(*free.get_or_insert(now), now, "threads leak memory");
    }
}

extern "C" fn overflow(depth: usize) {
    // `black_box` hides from the compiler that this never ends, and stops it
    // from turning the recursion into a loop.
    let frame = black_box([depth; 32]);
    if black_box(true) {
        overflow(depth + 1);
    }
    black_box(frame);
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
