//! Tests that run inside the booted kernel, picked with `test=<name>` on the
//! kernel command line. `xtask` checks the serial output and exit code.

use crate::{
    Programs, ipc,
    memory::Memory,
    paging::{Access, MapError},
    println,
    process::{self, LoadError},
    qemu,
    thread::{self, ExitStatus, MAX_THREADS, SpawnError},
    timer,
    trap::{self, Fault},
};
use core::{
    arch::asm,
    hint::black_box,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
};
use kcore::{
    capability::{Capability, Object, Rights},
    elf::ElfError,
    frame::{FRAME_SIZE, Frame},
};

pub fn run(name: &str, memory: &mut Memory, programs: &Programs) -> ! {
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
        "yield" => threads_take_turns(memory),
        "preempt" => busy_threads_share_the_cpu(memory),
        "thread-reuse" => exited_threads_are_reused(memory),
        "stack-overflow" => {
            thread::spawn(memory, overflow, 0).expect("spawning");
            thread::yield_now();
        }
        "user" => programs_run_and_end(memory, programs),
        "user-faults" => bad_programs_only_hurt_themselves(memory, programs.get("probe")),
        "user-preempt" => busy_program_is_preempted(memory, programs.get("probe")),
        "user-sse" => programs_keep_their_sse_state(memory, programs.get("probe")),
        "user-reuse" => ended_programs_leak_nothing(memory, programs.get("probe")),
        "ipc-calls" => clients_get_their_own_replies(memory, programs.get("ipc")),
        "ipc-death" => dead_servers_release_their_callers(memory, programs.get("ipc")),
        "ipc-rules" => ipc_needs_the_right_capability(memory, programs.get("ipc")),
        "ipc-notify" => notifications_arrive(memory, programs.get("ipc")),
        "bad-elf" => bad_files_are_refused(memory, programs),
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

/// Which thread ran in each turn, one decimal digit per turn.
static TURNS: AtomicU64 = AtomicU64::new(0);

/// Threads that yield must run in order, and each must find the registers it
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

const LOG: Capability = Capability {
    object: Object::Log,
    rights: Rights::WRITE,
    badge: 0,
};

/// Runs a program to its end.
fn run_program(memory: &mut Memory, file: &[u8], argument: u64, caps: &[Capability]) -> ExitStatus {
    let thread = process::start(memory, file, argument, caps).expect("starting a program");
    thread::wait(memory, thread)
}

fn programs_run_and_end(memory: &mut Memory, programs: &Programs) {
    let hello = programs.get("hello");
    let probe = programs.get("probe");
    assert_eq!(run_program(memory, hello, 0, &[LOG]), ExitStatus::Exited(0));
    // Without the capability, the same program can't print.
    assert_eq!(run_program(memory, hello, 0, &[]), ExitStatus::Exited(1));
    assert_eq!(run_program(memory, probe, 14, &[]), ExitStatus::Exited(0));

    assert_eq!(run_program(memory, probe, 0, &[]), ExitStatus::Exited(7));
    assert_eq!(run_program(memory, probe, 9, &[LOG]), ExitStatus::Exited(0));
    assert_eq!(run_program(memory, probe, 13, &[]), ExitStatus::Exited(0));
}

/// Each argument makes the probe break a rule. It must be killed for exactly
/// that, and the kernel must carry on.
fn bad_programs_only_hurt_themselves(memory: &mut Memory, probe: &[u8]) {
    const INVALID_OPCODE: u64 = 6;
    const PROTECTION: u64 = 13;
    const PAGE_FAULT: u64 = 14;
    // Bits of a page fault's error code.
    const PRESENT: u64 = 1;
    const WRITE: u64 = 2;
    const USER: u64 = 4;
    const EXECUTE: u64 = 16;
    // An IDT entry's number, in a protection fault's error code.
    const IDT: u64 = 2;

    for (argument, vector, error) in [
        (1, PAGE_FAULT, PRESENT | USER),
        (2, PAGE_FAULT, PRESENT | WRITE | USER),
        (3, PAGE_FAULT, PRESENT | USER | EXECUTE),
        (4, PROTECTION, 0),
        (5, INVALID_OPCODE, 0),
        (6, PROTECTION, 32 << 3 | IDT),
        (7, PROTECTION, 0),
        (8, 0, 0),
        (11, PAGE_FAULT, WRITE | USER),
        (15, PROTECTION, 0),
    ] {
        let status = run_program(memory, probe, argument, &[LOG]);
        let ExitStatus::Killed(fault) = status else {
            panic!("probe {argument} got away with it: {status:?}");
        };
        println!("probe {argument}: {fault}");
        assert_eq!((fault.vector, fault.error), (vector, error));
    }
    // Pushing to an impossible stack pointer is a stack fault on real CPUs and a
    // page fault in QEMU's emulator, so only check that it ends the program.
    let status = run_program(memory, probe, 12, &[LOG]);
    assert!(matches!(status, ExitStatus::Killed(_)), "{status:?}");
    // Reading kernel memory reports the address, so check one of those.
    let status = run_program(memory, probe, 1, &[]);
    let address = Some(0xffff_ffff_8000_0000);
    assert!(matches!(status, ExitStatus::Killed(Fault { address: a, .. }) if a == address));
}

/// A program that never makes a syscall must not stop anything else.
fn busy_program_is_preempted(memory: &mut Memory, probe: &[u8]) {
    process::start(memory, probe, 10, &[]).expect("starting a program");
    let end = timer::ticks() + 20;
    while timer::ticks() < end {
        trap::wait_for_interrupt();
    }
    // Another program still gets to run.
    assert_eq!(run_program(memory, probe, 0, &[]), ExitStatus::Exited(7));
}

fn programs_keep_their_sse_state(memory: &mut Memory, probe: &[u8]) {
    let threads = [101, 102, 103]
        .map(|argument| process::start(memory, probe, argument, &[]).expect("starting a program"));
    for thread in threads {
        assert_eq!(thread::wait(memory, thread), ExitStatus::Exited(0));
    }
}

/// Programs that exit, and programs that are killed, must give back all memory.
fn ended_programs_leak_nothing(memory: &mut Memory, probe: &[u8]) {
    // The first one also maps a kernel stack, which stays.
    run_program(memory, probe, 0, &[]);
    let free = memory.frames.count_free();
    for _ in 0..100 {
        assert_eq!(run_program(memory, probe, 0, &[]), ExitStatus::Exited(7));
        assert!(matches!(
            run_program(memory, probe, 5, &[]),
            ExitStatus::Killed(_)
        ));
    }
    assert_eq!(memory.frames.count_free(), free);

    // Running out of memory halfway must not leak either.
    let mut taken = None;
    let page = |frame: Frame| memory.direct_map.pointer::<Option<Frame>>(frame);
    while memory.frames.count_free() > 10 {
        let frame = memory.frames.allocate().expect("some are free");
        // SAFETY: the frame was free. It holds the previous one, as a list.
        unsafe { page(frame).write(taken) };
        taken = Some(frame);
    }
    assert_eq!(
        process::start(memory, probe, 0, &[]),
        Err(LoadError::OutOfMemory)
    );
    assert_eq!(memory.frames.count_free(), 10);
    while let Some(frame) = taken {
        // SAFETY: written above.
        taken = unsafe { memory.direct_map.pointer::<Option<Frame>>(frame).read() };
        memory.frames.free(frame).expect("it was allocated");
    }
    assert_eq!(memory.frames.count_free(), free);
}

/// Roles of the `ipc` program.
const SERVE: u64 = 0;
const CLIENT: u64 = 1;
const STOP_SERVER: u64 = 2;
const RECEIVE_AND_EXIT: u64 = 3;
const RECEIVE_AND_CRASH: u64 = 4;
const EXPECT_DISCONNECT: u64 = 5;
const MISUSE: u64 = 6;
const WAIT: u64 = 7;
const NOTIFY_TWICE: u64 = 8;
const FORWARD: u64 = 9;
const CALL_ONCE: u64 = 10;
const REPLY_LATE: u64 = 11;

/// A new endpoint. Returns a function that makes capabilities to it.
fn new_endpoint() -> impl Fn(Rights, u64) -> Capability {
    let id = ipc::create_endpoint().expect("creating an endpoint");
    move |rights, badge| Capability {
        object: Object::Endpoint(id),
        rights,
        badge,
    }
}

fn new_notification() -> impl Fn(Rights, u64) -> Capability {
    let id = ipc::create_notification().expect("creating a notification");
    move |rights, badge| Capability {
        object: Object::Notification(id),
        rights,
        badge,
    }
}

fn run_until_blocked(thread: usize) {
    while !thread::is_blocked(thread) {
        thread::idle();
    }
}

/// Runs an IPC test on the normal path and on the fast path. The programs must
/// end the same way.
fn on_both_paths<T: PartialEq + core::fmt::Debug>(mut test: impl FnMut() -> T) {
    ipc::use_fast_path(false);
    let before = ipc::fast_switches();
    let normal = test();
    assert_eq!(ipc::fast_switches(), before);
    ipc::use_fast_path(true);
    let fast = test();
    println!("normal and fast path: {fast:?}");
    assert_eq!(normal, fast);
}

/// Two servers with two clients each. Every client checks its replies, and that
/// they carry its badge. A mixed-up message would change a server's exit code.
fn clients_get_their_own_replies(memory: &mut Memory, file: &[u8]) {
    on_both_paths(|| {
        let mut start = |role, caps: &[Capability]| {
            process::start(memory, file, role, caps).expect("starting a program")
        };
        let endpoints = [new_endpoint(), new_endpoint()];
        // One client starts before its server, and one after.
        let early = [0, 1].map(|i| start(CLIENT, &[endpoints[i](Rights::SEND, 10 + i as u64)]));
        let servers = [0, 1].map(|i| start(SERVE, &[endpoints[i](Rights::RECV, 0)]));
        let late = [0, 1].map(|i| start(CLIENT, &[endpoints[i](Rights::SEND, 20 + i as u64)]));
        for i in [0, 1] {
            let badge = i as u64;
            assert_eq!(
                thread::wait(memory, early[i]),
                ExitStatus::Exited(10 + badge)
            );
            assert_eq!(
                thread::wait(memory, late[i]),
                ExitStatus::Exited(20 + badge)
            );
            let stop = run_program(memory, file, STOP_SERVER, &[endpoints[i](Rights::SEND, 0)]);
            assert_eq!(stop, ExitStatus::Exited(0));
        }
        let sums = servers.map(|server| thread::wait(memory, server));
        assert_ne!(sums[0], sums[1], "the servers got different badges");
        sums
    });
    // Each server has two clients with 200 calls each, and most of their calls
    // and replies find the other side waiting.
    let fast = ipc::fast_switches();
    println!("{fast} fast switches");
    assert!(fast > 400);
}

fn dead_servers_release_their_callers(memory: &mut Memory, file: &[u8]) {
    let free = memory.frames.count_free();
    on_both_paths(|| {
        for role in [RECEIVE_AND_EXIT, RECEIVE_AND_CRASH] {
            let endpoint = new_endpoint();
            let mut start = |role, rights, badge| {
                process::start(memory, file, role, &[endpoint(rights, badge)])
                    .expect("starting a program")
            };
            // The server takes one call. The others are still queued.
            let clients = [1, 2, 3].map(|badge| start(EXPECT_DISCONNECT, Rights::SEND, badge));
            let server = start(role, Rights::RECV, 0);
            for client in clients {
                assert_eq!(thread::wait(memory, client), ExitStatus::Exited(0));
            }
            let status = thread::wait(memory, server);
            assert_eq!(
                matches!(status, ExitStatus::Killed(_)),
                role == RECEIVE_AND_CRASH
            );
        }
        // As long as one server is left, the endpoint keeps working.
        let endpoint = new_endpoint();
        let mut start = |role, rights, badge| {
            process::start(memory, file, role, &[endpoint(rights, badge)])
                .expect("starting a program")
        };
        let crasher = start(RECEIVE_AND_CRASH, Rights::RECV, 0);
        // Whoever receives first gets the first call.
        run_until_blocked(crasher);
        let survivor = start(SERVE, Rights::RECV, 0);
        let victim = start(CALL_ONCE, Rights::SEND, 5);
        assert_eq!(thread::wait(memory, victim), ExitStatus::Exited(1));
        assert!(matches!(
            thread::wait(memory, crasher),
            ExitStatus::Killed(_)
        ));
        let caps = [endpoint(Rights::SEND, 9)];
        assert_eq!(
            run_program(memory, file, CLIENT, &caps),
            ExitStatus::Exited(9)
        );
        assert_eq!(
            run_program(memory, file, STOP_SERVER, &caps),
            ExitStatus::Exited(0)
        );
        thread::wait(memory, survivor)
    });
    // Only kernel stacks may stay behind, for reuse.
    let stacks = MAX_THREADS as u32 * 6;
    assert!(memory.frames.count_free() as u32 + stacks >= free as u32);
}

fn ipc_needs_the_right_capability(memory: &mut Memory, file: &[u8]) {
    on_both_paths(|| {
        let caps = [
            new_endpoint()(Rights::SEND, 0),
            new_endpoint()(Rights::RECV, 0),
            new_notification()(Rights::NONE, 0),
        ];
        let misuse = run_program(memory, file, MISUSE, &caps);
        assert_eq!(misuse, ExitStatus::Exited(0));

        // A server that calls another server, which breaks the reply rules. The
        // client gets the badge of the server in the middle.
        let (front, back) = (new_endpoint(), new_endpoint());
        let mut start = |role, caps: &[Capability]| {
            process::start(memory, file, role, caps).expect("starting a program")
        };
        let threads = [
            start(FORWARD, &[front(Rights::RECV, 0), back(Rights::SEND, 77)]),
            start(REPLY_LATE, &[back(Rights::RECV, 0)]),
            start(CALL_ONCE, &[front(Rights::SEND, 5)]),
        ];
        let statuses = threads.map(|thread| thread::wait(memory, thread));
        assert_eq!(statuses, [0, 0, 77].map(ExitStatus::Exited));
        statuses
    });
}

fn notifications_arrive(memory: &mut Memory, file: &[u8]) {
    on_both_paths(|| {
        // Bits set before anyone waits are kept, and they add up.
        let early = new_notification();
        for bit in [1, 4] {
            let caps = [early(Rights::SEND, bit)];
            let status = run_program(memory, file, NOTIFY_TWICE, &caps);
            assert_eq!(status, ExitStatus::Exited(0));
        }
        let got = run_program(memory, file, WAIT, &[early(Rights::RECV, 0)]);
        assert_eq!(got, ExitStatus::Exited(5));

        // A thread that waits first is woken up.
        let late = new_notification();
        let waiter = process::start(memory, file, WAIT, &[late(Rights::RECV, 0)])
            .expect("starting a program");
        run_until_blocked(waiter);
        let status = run_program(memory, file, NOTIFY_TWICE, &[late(Rights::SEND, 8)]);
        assert_eq!(status, ExitStatus::Exited(0));
        let got = thread::wait(memory, waiter);
        assert_eq!(got, ExitStatus::Exited(8));
        got
    });
}

fn bad_files_are_refused(memory: &mut Memory, programs: &Programs) {
    let free = memory.frames.count_free();
    let hello = programs.get("hello");
    for (file, error) in [
        (&b""[..], ElfError::Truncated),
        (&[0; 100][..], ElfError::Unsupported),
        (&hello[..hello.len() / 2], ElfError::Truncated),
    ] {
        assert_eq!(
            process::start(memory, file, 0, &[]),
            Err(LoadError::BadProgram(error))
        );
    }
    assert_eq!(memory.frames.count_free(), free);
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
