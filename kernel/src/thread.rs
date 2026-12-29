//! Kernel threads and the round-robin scheduler.
//!
//! Every function here must be called with interrupts off, which is how all
//! kernel code runs. A thread that turns them on can be preempted by the timer.

use crate::{
    memory::Memory,
    paging::{Access, MapError},
};
use core::arch::{asm, naked_asm};
use kcore::frame::FRAME_SIZE;

pub const MAX_THREADS: usize = 16;

/// Stacks sit in their own part of the address space, one slot per thread. The
/// lowest page of a slot is never mapped, so an overflow faults.
const STACKS: u64 = 0xffff_fe80_0000_0000;
const STACK_PAGES: u64 = 4;
const SLOT_SIZE: u64 = (STACK_PAGES + 1) * FRAME_SIZE;

pub type Entry = extern "C" fn(usize);

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// Never used, so it has no stack yet.
    Empty,
    Ready,
    /// Finished. A new thread can take over the slot and its stack.
    Exited,
}

#[derive(Clone, Copy)]
struct Thread {
    state: State,
    /// Where the thread's registers are saved while it isn't running.
    stack_pointer: u64,
}

struct Scheduler {
    threads: [Thread; MAX_THREADS],
    current: usize,
}

static mut SCHEDULER: Scheduler = Scheduler {
    threads: [Thread {
        state: State::Empty,
        stack_pointer: 0,
    }; MAX_THREADS],
    current: 0,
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

/// The thread whose guard page contains `address`.
pub fn guard_page_owner(address: u64) -> Option<usize> {
    let offset = address.checked_sub(STACKS)?;
    let slot = (offset / SLOT_SIZE) as usize;
    (slot < MAX_THREADS && offset % SLOT_SIZE < FRAME_SIZE).then_some(slot)
}

/// Creates a thread that runs `entry(argument)` and exits when that returns.
/// It starts with interrupts off, the next time the scheduler picks it.
pub fn spawn(memory: &mut Memory, entry: Entry, argument: usize) -> Result<usize, SpawnError> {
    assert_interrupts_off();
    let scheduler = &raw mut SCHEDULER;
    // SAFETY: with interrupts off on one CPU, nothing else is using this.
    let threads = unsafe { &mut (*scheduler).threads };
    let slot = threads
        .iter()
        .position(|t| t.state != State::Ready)
        .ok_or(SpawnError::TooManyThreads)?;
    if threads[slot].state == State::Empty {
        map_stack(memory, slot).map_err(|_| SpawnError::OutOfMemory)?;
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
    let top = stack_bottom(slot) + STACK_PAGES * FRAME_SIZE;
    let stack_pointer = top - size_of_val(&frame) as u64;
    // SAFETY: the stack is mapped, and no live thread uses it.
    unsafe { (stack_pointer as *mut [u64; 7]).write(frame) };
    threads[slot] = Thread {
        state: State::Ready,
        stack_pointer,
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
/// Call once, after exactly one [`spawn`].
pub unsafe fn run_first() -> ! {
    let mut boot_stack_pointer = 0;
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

/// Lets the next ready thread run. Returns when it's this thread's turn again.
pub extern "C" fn yield_now() {
    assert_interrupts_off();
    let scheduler = &raw mut SCHEDULER;
    // SAFETY: with interrupts off on one CPU, nothing else is using the
    // scheduler. The references end before the switch, and a ready thread's
    // stack pointer always comes from `spawn` or an earlier switch.
    unsafe {
        let old = (*scheduler).current;
        let threads = &(*scheduler).threads;
        // Ends with `old` itself, in case no other thread is ready.
        let next = (1..=MAX_THREADS)
            .map(|step| (old + step) % MAX_THREADS)
            .find(|&slot| threads[slot].state == State::Ready)
            .expect("no thread is ready");
        if next == old {
            return;
        }
        let new_stack_pointer = threads[next].stack_pointer;
        (*scheduler).current = next;
        switch(
            &raw mut (*scheduler).threads[old].stack_pointer,
            new_stack_pointer,
        );
    }
}

/// Ends the current thread.
extern "C" fn exit() -> ! {
    assert_interrupts_off();
    // SAFETY: as in `yield_now`. The stack stays mapped, and `spawn` can't
    // reuse it before the switch, because nothing else runs until then.
    unsafe {
        let current = SCHEDULER.current;
        SCHEDULER.threads[current].state = State::Exited;
    }
    yield_now();
    unreachable!("an exited thread ran again");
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
        "call {exit}",
        exit = sym exit,
    )
}

fn assert_interrupts_off() {
    const INTERRUPTS_ON: u64 = 1 << 9;
    let flags: u64;
    // SAFETY: reading the flags has no side effects.
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(preserves_flags)) };
    assert!(
        flags & INTERRUPTS_ON == 0,
        "scheduler used with interrupts on"
    );
}
