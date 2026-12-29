//! Kernel threads and the round-robin scheduler.
//!
//! Every function here must be called with interrupts off, which is how all
//! kernel code runs. A thread that turns them on can be preempted by the timer.

use crate::{
    cpu::{self, FpuState},
    ipc,
    memory::Memory,
    paging::{self, Access, AddressSpace, MapError},
    process, timer,
    trap::{self, Fault, TrapFrame},
};
use abi::Error;
use core::arch::{asm, naked_asm};
use kcore::{
    frame::{FRAME_SIZE, Frame},
    ipc::Notifier,
    object::{ObjectId, THREAD_FRAMES},
};

pub const MAX_THREADS: usize = 64;

/// Stacks sit in their own part of the address space, one slot per thread. The
/// lowest page of a slot is never mapped, so an overflow faults.
const STACKS: u64 = 0xffff_fe80_0000_0000;
const STACK_PAGES: u64 = THREAD_FRAMES as u64;
const SLOT_SIZE: u64 = (STACK_PAGES + 1) * FRAME_SIZE;

pub type Entry = extern "C" fn(usize);

/// What a blocked thread's syscall returns when it wakes up.
pub type Wake = Result<(), Error>;

/// The deadline of a thread that blocks for as long as it takes.
pub const NEVER: u64 = u64::MAX;

/// How a program ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitStatus {
    Exited(u64),
    Killed(Fault),
}

/// What a program's thread runs.
#[derive(Clone, Copy)]
pub struct Program {
    pub space: ObjectId,
    pub capabilities: ObjectId,
    pub entry: u64,
    pub stack: u64,
    pub argument: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Has no stack.
    Empty,
    /// Made from untyped memory, but not started.
    New,
    Ready,
    /// Waiting in IPC or sleeping until [`wake`].
    Blocked,
    /// A program that ended. It keeps the slot until its memory is reset.
    Ended(ExitStatus),
    /// A kernel thread that finished. A new one can take over its stack.
    Finished,
}

struct Thread {
    state: State,
    /// Where the thread's registers are saved while it isn't running.
    stack_pointer: u64,
    fpu: FpuState,
    /// The base of the `fs` segment.
    thread_pointer: u64,
    /// The object that holds the stack, unless this is a kernel thread.
    object: Option<ObjectId>,
    program: Option<Program>,
    /// Gets told when the program ends.
    watcher: Option<Notifier>,
    wake: Wake,
    /// The tick at which it stops being blocked.
    deadline: u64,
}

impl Thread {
    const EMPTY: Self = Self {
        state: State::Empty,
        stack_pointer: 0,
        fpu: FpuState::new(),
        thread_pointer: 0,
        object: None,
        program: None,
        watcher: None,
        wake: Ok(()),
        deadline: NEVER,
    };
}

struct Scheduler {
    threads: [Thread; MAX_THREADS],
    current: usize,
    /// The page tables kernel threads use.
    kernel_root: u64,
}

static mut SCHEDULER: Scheduler = Scheduler {
    threads: [const { Thread::EMPTY }; MAX_THREADS],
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

/// The threads. The reference must end before anything else uses them.
fn threads() -> &'static mut [Thread; MAX_THREADS] {
    assert_interrupts_off();
    let scheduler = &raw mut SCHEDULER;
    // SAFETY: with interrupts off on one CPU, nothing else is using this, and
    // no function here holds on to the reference while it calls another.
    unsafe { &mut (*scheduler).threads }
}

/// Creates a kernel thread that runs `entry(argument)` and ends when that
/// returns. It starts with interrupts off, the next time the scheduler picks it.
/// Only works before [`crate::kernel::take_over`].
pub fn spawn(memory: &mut Memory, entry: Entry, argument: usize) -> Result<usize, SpawnError> {
    let free = |t: &Thread| matches!(t.state, State::Empty | State::Finished);
    let slot = threads().iter().position(free);
    let slot = slot.ok_or(SpawnError::TooManyThreads)?;
    if threads()[slot].state == State::Empty {
        map_stack(memory, slot).map_err(|_| SpawnError::OutOfMemory)?;
    }
    threads()[slot] = Thread {
        state: State::Ready,
        stack_pointer: prepare_stack(slot, entry, argument),
        ..Thread::EMPTY
    };
    Ok(slot)
}

/// Writes what [`switch`] pops when it first resumes a thread.
fn prepare_stack(slot: usize, entry: Entry, argument: usize) -> u64 {
    // r15, r14, r13, r12, rbx, rbp, then the return address.
    let frame: [u64; 7] = [
        0,
        0,
        argument as u64,
        entry as usize as u64,
        0,
        0,
        start_thread as *const () as u64,
    ];
    let stack_pointer = stack_top(slot) - size_of_val(&frame) as u64;
    // SAFETY: the caller made sure that the stack is mapped, and that the
    // thread isn't running.
    unsafe { (stack_pointer as *mut [u64; 7]).write(frame) };
    stack_pointer
}

/// A slot for [`create`].
pub fn free_slot() -> Option<usize> {
    threads().iter().position(|t| t.state == State::Empty)
}

/// Gives a slot to a new thread object, and maps the object as its stack.
pub fn create(kernel: &mut AddressSpace, slot: usize, object: ObjectId) {
    assert!(threads()[slot].state == State::Empty);
    for page in 0..STACK_PAGES {
        let frame = Frame::number(object.frame().index() + page as usize);
        let address = stack_bottom(slot) + page * FRAME_SIZE;
        // SAFETY: the object's frames are for this alone. The main thread's
        // stack is in the same page table, so that exists.
        unsafe { kernel.map_with_tables(address, frame, Access::ReadWrite) }
            .expect("mapping a kernel stack");
    }
    threads()[slot] = Thread {
        state: State::New,
        object: Some(object),
        ..Thread::EMPTY
    };
}

/// Removes a thread, whatever it is doing. Returns the program, whose objects it
/// used, if it was started.
pub fn destroy(kernel: &mut AddressSpace, object: ObjectId) -> Option<Program> {
    let slot = find(object)?;
    assert!(slot != current(), "a thread can't destroy itself");
    ipc::thread_ended(slot);
    let program = threads()[slot].program;
    threads()[slot] = Thread::EMPTY;
    for page in 0..STACK_PAGES {
        // SAFETY: the thread is gone, and isn't running now.
        unsafe { kernel.unmap(stack_bottom(slot) + page * FRAME_SIZE) };
    }
    program
}

/// Sets the current thread's `fs` base.
pub fn set_thread_pointer(address: u64) -> Result<(), Error> {
    if !paging::is_user_address(address) {
        return Err(Error::BadArgument);
    }
    threads()[current()].thread_pointer = address;
    cpu::set_thread_pointer(address);
    Ok(())
}

/// Makes a new thread ready to run a program.
pub fn start(object: ObjectId, program: Program) -> Result<(), Error> {
    let slot = find(object).ok_or(Error::BadHandle)?;
    if threads()[slot].state != State::New {
        return Err(Error::InUse);
    }
    let stack_pointer = prepare_stack(slot, process::enter, 0);
    let thread = &mut threads()[slot];
    thread.state = State::Ready;
    thread.stack_pointer = stack_pointer;
    thread.program = Some(program);
    Ok(())
}

/// Tells `watcher` when a thread ends, or now if it has.
pub fn watch(object: ObjectId, watcher: Notifier) -> Result<(), Error> {
    let slot = find(object).ok_or(Error::BadHandle)?;
    let thread = &mut threads()[slot];
    thread.watcher = Some(watcher);
    if matches!(thread.state, State::Ended(_)) {
        ipc::signal(watcher);
    }
    Ok(())
}

pub enum Progress {
    NotStarted,
    Running,
    Ended(ExitStatus),
}

pub fn progress(object: ObjectId) -> Option<Progress> {
    Some(match threads()[find(object)?].state {
        State::Ended(status) => Progress::Ended(status),
        State::Ready | State::Blocked => Progress::Running,
        State::Empty | State::New | State::Finished => Progress::NotStarted,
    })
}

/// The slot of a thread object. It has none after a reset that destroyed the
/// thread but couldn't free the memory.
fn find(object: ObjectId) -> Option<usize> {
    threads().iter().position(|t| t.object == Some(object))
}

/// The object of a thread, unless it's a kernel thread.
pub fn object(slot: usize) -> Option<ObjectId> {
    threads()[slot].object
}

/// The current thread's program.
pub fn program() -> Program {
    program_of(current())
}

pub fn program_of(slot: usize) -> Program {
    threads()[slot].program.expect("this is a kernel thread")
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
        let root = |slot: usize| match &threads[slot].program {
            Some(program) => program.space.frame().address(),
            None => (*scheduler).kernel_root,
        };
        // Every address space has the same kernel half, so this code and both
        // kernel stacks stay mapped.
        if root(next) != root(old) {
            paging::activate(root(next));
        }
        trap::set_kernel_stack(stack_top(next));
        cpu::clear_user_segments();
        cpu::set_thread_pointer(threads[next].thread_pointer);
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

/// Stops the current thread until [`wake`], or until the clock reaches the tick
/// `deadline`, which is an error.
pub fn block(deadline: u64) -> Wake {
    set_blocked(deadline);
    yield_now();
    wake_result()
}

/// Like [`block`], but runs `next` right away, whoever's turn it is.
pub fn block_and_run(next: usize, deadline: u64) -> Wake {
    set_blocked(deadline);
    switch_to(next);
    wake_result()
}

/// Stops the current thread for a while.
pub fn sleep(milliseconds: u64) {
    // Nothing else wakes it, because it isn't waiting for IPC.
    assert_eq!(block(timer::after(milliseconds)), Err(Error::TimedOut));
}

/// Wakes every thread whose deadline has come.
pub fn wake_late(now: u64) {
    for slot in 0..MAX_THREADS {
        let thread = &threads()[slot];
        if thread.state == State::Blocked && thread.deadline <= now {
            ipc::cancel(slot);
            wake(slot, Err(Error::TimedOut));
        }
    }
}

fn set_blocked(deadline: u64) {
    let thread = &mut threads()[current()];
    thread.state = State::Blocked;
    thread.deadline = deadline;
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

/// Where a program's thread keeps its user registers while it's in a syscall.
/// Entering the kernel always starts from the top of the thread's stack.
pub fn user_frame(slot: usize) -> *mut TrapFrame {
    assert!(slot < MAX_THREADS);
    (stack_top(slot) - size_of::<TrapFrame>() as u64) as *mut TrapFrame
}

/// Ends the current program.
pub fn exit(status: ExitStatus) -> ! {
    let current = current();
    ipc::thread_ended(current);
    if let Some(watcher) = threads()[current].watcher {
        ipc::signal(watcher);
    }
    leave(State::Ended(status))
}

/// Ends the current kernel thread.
extern "C" fn finish() -> ! {
    leave(State::Finished)
}

/// The stack stays mapped, and nothing can reuse it before the switch, because
/// nothing else runs until then.
fn leave(state: State) -> ! {
    threads()[current()].state = state;
    yield_now();
    unreachable!("an ended thread ran again");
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
extern "C" fn start_thread() {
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
