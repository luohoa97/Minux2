//! Kernel threads and the round-robin scheduler.
//!
//! Every function here must be called with interrupts off, which is how all
//! kernel code runs. A thread that turns them on can be preempted by the timer.

use crate::{
    cpu::{self, FpuState},
    ipc,
    memory::Memory,
    paging::{self, Access, MapError},
    process::Process,
    trap::{self, Fault, TrapFrame},
};
use abi::Error;
use core::arch::{asm, naked_asm};
use kcore::frame::FRAME_SIZE;

pub const MAX_THREADS: usize = 16;

/// Stacks sit in their own part of the address space, one slot per thread. The
/// lowest page of a slot is never mapped, so an overflow faults.
const STACKS: u64 = 0xffff_fe80_0000_0000;
const STACK_PAGES: u64 = 4;
const SLOT_SIZE: u64 = (STACK_PAGES + 1) * FRAME_SIZE;

pub type Entry = extern "C" fn(usize);

/// What a blocked thread's syscall returns when it wakes up.
pub type Wake = Result<(), Error>;

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitStatus {
    Exited(u64),
    Killed(Fault),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Never used, so it has no stack yet.
    Empty,
    Ready,
    /// Waiting in IPC until [`wake`].
    Blocked,
    /// A program that ended. It keeps the slot until [`wait`] collects it.
    Ended(ExitStatus),
    /// Finished. A new thread can take over the slot and its stack.
    Free,
}

struct Thread {
    state: State,
    /// Where the thread's registers are saved while it isn't running.
    stack_pointer: u64,
    fpu: FpuState,
    /// The program this thread runs, unless it's a kernel thread.
    process: Option<Process>,
    wake: Wake,
}

struct Scheduler {
    threads: [Thread; MAX_THREADS],
    current: usize,
    /// The page tables kernel threads use.
    kernel_root: u64,
}

static mut SCHEDULER: Scheduler = Scheduler {
    threads: [const {
        Thread {
            state: State::Empty,
            stack_pointer: 0,
            fpu: FpuState::new(),
            process: None,
            wake: Ok(()),
        }
    }; MAX_THREADS],
    current: 0,
    kernel_root: 0,
};

#[derive(Debug, PartialEq, Eq)]
pub enum SpawnError {
    TooManyThreads,
    OutOfMemory,
}

/// The lowest usable address of a thread's stack.
const fn stack_bottom(slot: usize) -> u64 {
    STACKS + slot as u64 * SLOT_SIZE + FRAME_SIZE
}

const fn stack_top(slot: usize) -> u64 {
    stack_bottom(slot) + STACK_PAGES * FRAME_SIZE
}

/// The thread whose guard page contains `address`.
pub fn guard_page_owner(address: u64) -> Option<usize> {
    let offset = address.checked_sub(STACKS)?;
    let slot = (offset / SLOT_SIZE) as usize;
    (slot < MAX_THREADS && offset % SLOT_SIZE < FRAME_SIZE).then_some(slot)
}

/// Creates a thread that runs `entry(argument)` and exits when that returns.
/// It starts with interrupts off, the next time the scheduler picks it.
pub fn spawn(memory: &mut Memory, entry: Entry, argument: usize) -> Result<usize, SpawnError> {
    spawn_thread(memory, entry, argument, None).map_err(|(error, _)| error)
}

/// Creates a thread that runs `entry` with a program's address space active.
/// If that fails, it gives the program back.
#[expect(clippy::result_large_err, reason = "there is no heap to box it on")]
pub fn spawn_process(
    memory: &mut Memory,
    entry: Entry,
    process: Process,
) -> Result<usize, (SpawnError, Process)> {
    spawn_thread(memory, entry, 0, Some(process))
        .map_err(|(error, process)| (error, process.expect("it was passed in")))
}

#[expect(clippy::result_large_err, reason = "there is no heap to box it on")]
fn spawn_thread(
    memory: &mut Memory,
    entry: Entry,
    argument: usize,
    process: Option<Process>,
) -> Result<usize, (SpawnError, Option<Process>)> {
    assert_interrupts_off();
    let scheduler = &raw mut SCHEDULER;
    // SAFETY: with interrupts off on one CPU, nothing else is using this.
    let threads = unsafe { &mut (*scheduler).threads };
    let free = |t: &Thread| matches!(t.state, State::Empty | State::Free);
    let Some(slot) = threads.iter().position(free) else {
        return Err((SpawnError::TooManyThreads, process));
    };
    if threads[slot].state == State::Empty && map_stack(memory, slot).is_err() {
        return Err((SpawnError::OutOfMemory, process));
    }

    // What `switch` expects to pop: r15, r14, r13, r12, rbx, rbp, then the
    // return address.
    let frame: [u64; 7] = [
        0,
        0,
        argument as u64,
        entry as usize as u64,
        0,
        0,
        start as *const () as u64,
    ];
    let stack_pointer = stack_top(slot) - size_of_val(&frame) as u64;
    // SAFETY: the stack is mapped, and no live thread uses it.
    unsafe { (stack_pointer as *mut [u64; 7]).write(frame) };
    threads[slot] = Thread {
        state: State::Ready,
        stack_pointer,
        fpu: FpuState::new(),
        process,
        wake: Ok(()),
    };
    Ok(slot)
}

fn map_stack(memory: &mut Memory, slot: usize) -> Result<(), MapError> {
    let bottom = stack_bottom(slot);
    for page in 0..STACK_PAGES {
        if let Err(error) = memory.map_new_page(bottom + page * FRAME_SIZE, Access::ReadWrite) {
            for mapped in 0..page {
                // SAFETY: this function just mapped the page, and nothing uses it.
                unsafe { memory.unmap_and_free(bottom + mapped * FRAME_SIZE) };
            }
            return Err(error);
        }
    }
    Ok(())
}

/// Leaves the boot stack for the first thread, for good.
///
/// # Safety
/// Call once, after exactly one [`spawn`], with the kernel's page tables active.
pub unsafe fn run_first(kernel_root: u64) -> ! {
    let mut boot_stack_pointer = 0;
    // SAFETY: nothing else uses the scheduler yet.
    unsafe { SCHEDULER.kernel_root = kernel_root };
    trap::set_kernel_stack(stack_top(0));
    // SAFETY: the caller guarantees thread 0 is ready and never ran. The boot
    // stack's registers are saved but never restored.
    unsafe {
        switch(
            &raw mut boot_stack_pointer,
            SCHEDULER.threads[0].stack_pointer,
        )
    };
    unreachable!("nothing switches back to the boot stack");
}

/// Lets the next ready thread run. Returns when it's this thread's turn again,
/// with false if no other thread was ready.
pub fn yield_now() -> bool {
    assert_interrupts_off();
    let scheduler = &raw const SCHEDULER;
    // SAFETY: with interrupts off on one CPU, nothing else is using the
    // scheduler, and the reference ends before the switch.
    let (current, next) = unsafe {
        let current = (*scheduler).current;
        let threads = &(*scheduler).threads;
        // Ends with the current thread itself, in case no other is ready.
        let next = (1..=MAX_THREADS)
            .map(|step| (current + step) % MAX_THREADS)
            .find(|&slot| threads[slot].state == State::Ready);
        (current, next.expect("the main thread never blocks"))
    };
    if next != current {
        switch_to(next);
    }
    next != current
}

/// Lets other threads run, or halts until the next interrupt if there are none.
pub fn idle() {
    if !yield_now() {
        trap::wait_for_interrupt();
    }
}

/// Saves the current thread and resumes a ready one.
fn switch_to(next: usize) {
    let scheduler = &raw mut SCHEDULER;
    // SAFETY: every caller has checked that interrupts are off, so nothing else
    // is using the scheduler. The references end before the switch, and a ready
    // thread's stack pointer always comes from `spawn` or an earlier switch.
    unsafe {
        let old = (*scheduler).current;
        let threads = &(*scheduler).threads;
        assert!(next != old && threads[next].state == State::Ready);
        let new_stack_pointer = threads[next].stack_pointer;
        let root = |slot: usize| match &threads[slot].process {
            Some(process) => process.space.root(),
            None => (*scheduler).kernel_root,
        };
        // Every address space has the same kernel half, so this code and both
        // kernel stacks stay mapped.
        if root(next) != root(old) {
            paging::activate(root(next));
        }
        trap::set_kernel_stack(stack_top(next));
        cpu::clear_user_segments();
        (*scheduler).threads[old].fpu.save();
        (*scheduler).threads[next].fpu.restore();
        (*scheduler).current = next;
        switch(
            &raw mut (*scheduler).threads[old].stack_pointer,
            new_stack_pointer,
        );
    }
}

pub fn current() -> usize {
    assert_interrupts_off();
    // SAFETY: with interrupts off on one CPU, nothing changes this meanwhile.
    unsafe { SCHEDULER.current }
}

/// Stops the current thread until [`wake`].
pub fn block() -> Wake {
    set_blocked();
    yield_now();
    wake_result()
}

/// Like [`block`], but runs `next` right away, whoever's turn it is.
pub fn block_and_run(next: usize) -> Wake {
    set_blocked();
    switch_to(next);
    wake_result()
}

fn set_blocked() {
    let current = current();
    // SAFETY: `current` checked that interrupts are off.
    unsafe { SCHEDULER.threads[current].state = State::Blocked };
}

fn wake_result() -> Wake {
    let current = current();
    // SAFETY: as above.
    unsafe { SCHEDULER.threads[current].wake }
}

/// Makes a blocked thread ready, with the result of the syscall it blocked in.
pub fn wake(slot: usize, result: Wake) {
    assert_interrupts_off();
    let scheduler = &raw mut SCHEDULER;
    // SAFETY: as in `spawn_thread`.
    let thread = unsafe { &mut (*scheduler).threads[slot] };
    assert!(thread.state == State::Blocked, "waking a running thread");
    thread.state = State::Ready;
    thread.wake = result;
}

pub fn is_blocked(slot: usize) -> bool {
    assert_interrupts_off();
    let scheduler = &raw const SCHEDULER;
    // SAFETY: with interrupts off on one CPU, nothing else is using this.
    unsafe { (*scheduler).threads[slot].state == State::Blocked }
}

/// Where a program's thread keeps its user registers while it's in a syscall.
/// Entering the kernel always starts from the top of the thread's stack.
pub fn user_frame(slot: usize) -> *mut TrapFrame {
    assert!(slot < MAX_THREADS);
    (stack_top(slot) - size_of::<TrapFrame>() as u64) as *mut TrapFrame
}

/// Whether `f` holds for the program of any thread but `slot`.
pub fn any_other_program(slot: usize, f: impl Fn(&Process) -> bool) -> bool {
    assert_interrupts_off();
    let scheduler = &raw const SCHEDULER;
    // SAFETY: as in `spawn_thread`.
    let threads = unsafe { &(*scheduler).threads };
    threads.iter().enumerate().any(|(other, thread)| {
        let live = matches!(thread.state, State::Ready | State::Blocked);
        other != slot && live && thread.process.as_ref().is_some_and(&f)
    })
}

/// Ends the current program. Its memory stays until [`wait`] frees it, because
/// this code still runs in its address space.
pub fn exit(status: ExitStatus) -> ! {
    let current = current();
    with_process(|process| ipc::program_ended(current, process));
    leave(State::Ended(status))
}

/// Ends the current kernel thread.
extern "C" fn finish() -> ! {
    leave(State::Free)
}

fn leave(state: State) -> ! {
    assert_interrupts_off();
    // SAFETY: as in `yield_now`. The stack stays mapped, and `spawn` can't
    // reuse it before the switch, because nothing else runs until then.
    unsafe {
        let current = SCHEDULER.current;
        SCHEDULER.threads[current].state = state;
    }
    yield_now();
    unreachable!("an ended thread ran again");
}

/// Lets other threads run until a program ends, then frees its memory.
pub fn wait(memory: &mut Memory, slot: usize) -> ExitStatus {
    let scheduler = &raw mut SCHEDULER;
    loop {
        assert_interrupts_off();
        // SAFETY: with interrupts off on one CPU, nothing else is using this.
        // The reference ends before other threads run.
        let thread = unsafe { &mut (*scheduler).threads[slot] };
        if let State::Ended(status) = thread.state {
            let process = thread.process.take().expect("only programs end like this");
            // SAFETY: the program ended, so its address space isn't active and
            // nothing else uses its frames.
            unsafe { process.space.destroy_user(&mut memory.frames) };
            thread.state = State::Free;
            return status;
        }
        let live = matches!(thread.state, State::Ready | State::Blocked);
        assert!(live, "waiting for no one");
        idle();
    }
}

/// Runs `f` on the current thread's program. `f` must not switch threads.
pub fn with_process<T>(f: impl FnOnce(&Process) -> T) -> T {
    assert_interrupts_off();
    let scheduler = &raw const SCHEDULER;
    // SAFETY: with interrupts off on one CPU, nothing changes the scheduler
    // while `f` runs.
    let process = unsafe { (*scheduler).threads[(*scheduler).current].process.as_ref() };
    f(process.expect("this is a kernel thread"))
}

/// Saves the current thread's registers and stack pointer, and resumes another
/// thread where it last called this.
///
/// Only the registers a function must preserve are saved, because the compiler
/// already treats the others as lost across the call.
///
/// # Safety
/// `new` must be a stack pointer that this function saved, or one that `spawn`
/// prepared, and each may be resumed only once.
#[unsafe(naked)]
unsafe extern "C" fn switch(old: *mut u64, new: u64) {
    naked_asm!(
        "push rbp",
        "push rbx",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "mov [rdi], rsp",
        "mov rsp, rsi",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbx",
        "pop rbp",
        "ret",
    )
}

/// Where a new thread begins, with its entry point in r12 and argument in r13.
#[unsafe(naked)]
extern "C" fn start() {
    naked_asm!(
        "mov rdi, r13",
        "call r12",
        "cli", // the entry point may have turned interrupts on
        "call {finish}",
        finish = sym finish,
    )
}

pub fn assert_interrupts_off() {
    const INTERRUPTS_ON: u64 = 1 << 9;
    let flags: u64;
    // SAFETY: reading the flags has no side effects.
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(preserves_flags)) };
    assert!(
        flags & INTERRUPTS_ON == 0,
        "scheduler used with interrupts on"
    );
}
