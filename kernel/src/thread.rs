//! Kernel threads, and switching between them. Whose turn it is decides
//! [`kcore::schedule`].
//!
//! Every function here must be called with the kernel's lock, which is how nearly all
//! kernel code runs. A thread that turns interrupts on can be preempted by the timer.
//!
//! All CPUs take threads from one schedule. Each has an idle thread for when none is
//! ready, which only runs there and isn't in the schedule.

use crate::{
    cpu::{self, FpuState},
    ipc, kernel,
    memory::Memory,
    paging::{self, KernelSpace},
    process,
    smp::{self, MAX_CPUS},
    timer,
    trap::{self, Fault, TrapFrame},
};
use abi::Error;
use core::{arch::naked_asm, mem::MaybeUninit};
use kcore::{
    frame::{FRAME_SIZE, Frame},
    ipc::Notifier,
    object::{ObjectId, Objects, THREAD_FRAMES},
    paging::{KernelAccess, MapError, is_user_address},
    schedule::{Schedule, Urgency},
};

/// Each one takes about 1 KB, whether it's used or not.
pub const MAX_THREADS: usize = 2048;
/// The idle threads come after all others.
const SLOTS: usize = MAX_THREADS + MAX_CPUS;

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
    /// Waits for a CPU.
    Ready,
    /// One CPU runs it.
    Running,
    /// Runs if a CPU has nothing else to do.
    Idle,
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
    /// For how many [`timer::cycles`] it ran, until it last stopped. It also has those of
    /// threads of the same program that are gone.
    cycles: u64,
    /// The highest answer of [`cpu_time`] so far.
    cpu_time: u64,
    /// The top-level page table of the second view of its memory, while it has that one.
    view: Option<u64>,
    /// Where it goes on after a page fault, and with which stack pointer.
    on_fault: Option<(u64, u64)>,
    /// The fault that it handles now, and its registers from before.
    fault: Option<(Fault, TrapFrame)>,
}

impl Thread {
    /// Whether it belongs to the program with this address space.
    fn is_in(&self, space: ObjectId) -> bool {
        self.program.is_some_and(|program| program.space == space)
    }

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
        cycles: 0,
        cpu_time: 0,
        view: None,
        on_fault: None,
        fault: None,
    };
}

/// What a CPU is doing.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cpu {
    /// Runs a thread.
    Busy,
    /// Waits for an interrupt.
    Halted,
    /// Woke up, or will soon, and then looks for a thread.
    Waking,
}

struct Scheduler {
    threads: [Thread; SLOTS],
    /// Which one each CPU runs.
    current: [usize; MAX_CPUS],
    /// What the CPU's [`timer::cycles`] were when that started.
    since: [u64; MAX_CPUS],
    cpus: [Cpu; MAX_CPUS],
    schedule: Schedule<MAX_THREADS>,
    /// Whether a thread became ready that maybe shouldn't wait for the timer.
    woke: bool,
    /// All slots from this one on are empty, up to the idle threads. So only those before
    /// need a look.
    used: usize,
    /// No thread's deadline comes before this tick.
    earliest: u64,
    /// The program that the main thread waits for.
    awaited: Option<ObjectId>,
}

/// [`init`] fills this in. Otherwise all these empty slots would be in the kernel's file.
static mut SCHEDULER: MaybeUninit<Scheduler> = MaybeUninit::uninit();

/// Prepares the scheduler.
///
/// # Safety
/// Call once, before anything else here and before [`smp::acquire`].
pub unsafe fn init() {
    // A copy of this, because it's large for a stack too.
    static SCHEDULE: Schedule<MAX_THREADS> = Schedule::new();
    let scheduler = (&raw mut SCHEDULER).cast::<Scheduler>();
    // SAFETY: nothing else uses it yet, and this writes every field. It is too large to put
    // it together on the stack.
    unsafe {
        let threads = (&raw mut (*scheduler).threads).cast::<Thread>();
        for slot in 0..SLOTS {
            threads.add(slot).write(Thread::EMPTY);
        }
        (&raw mut (*scheduler).schedule).copy_from_nonoverlapping(&raw const SCHEDULE, 1);
        (&raw mut (*scheduler).current).write([MAIN; MAX_CPUS]);
        (&raw mut (*scheduler).since).write([0; MAX_CPUS]);
        (&raw mut (*scheduler).cpus).write([Cpu::Busy; MAX_CPUS]);
        (&raw mut (*scheduler).woke).write(false);
        (&raw mut (*scheduler).used).write(0);
        (&raw mut (*scheduler).earliest).write(NEVER);
        (&raw mut (*scheduler).awaited).write(None);
    }
}

/// The slot of the main thread, which is the first.
const MAIN: usize = 0;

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
    (slot < SLOTS && offset % SLOT_SIZE < FRAME_SIZE).then_some(slot)
}

/// The reference must end before anything else uses the scheduler.
fn scheduler() -> &'static mut Scheduler {
    smp::assert_locked();
    let scheduler = (&raw mut SCHEDULER).cast::<Scheduler>();
    // SAFETY: `init` filled it in. With the lock, nothing else is using this, and no function
    // here holds on to the reference while it calls another.
    unsafe { &mut *scheduler }
}

/// As for [`scheduler`].
fn threads() -> &'static mut [Thread; SLOTS] {
    &mut scheduler().threads
}

/// All threads but the idle ones. Some of these slots can be empty, too.
fn used_threads() -> &'static mut [Thread] {
    let scheduler = scheduler();
    &mut scheduler.threads[..scheduler.used]
}

/// Puts a new thread into an empty or finished slot.
fn fill_slot(slot: usize, thread: Thread) {
    let scheduler = scheduler();
    scheduler.threads[slot] = thread;
    scheduler.used = scheduler.used.max(slot + 1);
}

/// The slot of a CPU's idle thread.
const fn idle_slot(cpu: usize) -> usize {
    MAX_THREADS + cpu
}

/// The top of the stack of a CPU's idle thread.
pub fn idle_stack(cpu: usize) -> u64 {
    assert!(cpu < MAX_CPUS);
    stack_top(idle_slot(cpu))
}

/// Adds the page tables for all stacks, so that [`create`] only needs to map pages.
pub fn prepare_stacks(memory: &mut Memory) -> Result<(), SpawnError> {
    /// How much one page table covers.
    const TABLE: u64 = 512 * FRAME_SIZE;
    for place in (STACKS..stack_top(SLOTS - 1)).step_by(TABLE as usize) {
        // The first page is a guard page, and all others here can't be in use yet either,
        // except for the main thread's. The table stays.
        let result = memory.map_new_page(place, KernelAccess::Read);
        result.map_err(|_| SpawnError::OutOfMemory)?;
        // SAFETY: nothing uses it.
        unsafe { memory.unmap_and_free(place) };
    }
    Ok(())
}

/// Gives a CPU its idle thread. Call this once for each, before it runs any thread.
pub fn make_idle(memory: &mut Memory, cpu: usize) -> Result<(), SpawnError> {
    extern "C" fn entry(_: usize) {
        idle_loop()
    }
    let slot = idle_slot(cpu);
    map_stack(memory, slot).map_err(|_| SpawnError::OutOfMemory)?;
    threads()[slot] = Thread {
        state: State::Idle,
        stack_pointer: prepare_stack(slot, entry, 0),
        ..Thread::EMPTY
    };
    if cpu != smp::this_cpu() {
        // It starts out with this thread.
        scheduler().current[cpu] = slot;
        scheduler().cpus[cpu] = Cpu::Waking;
    }
    Ok(())
}

/// Runs threads on this CPU forever, and sleeps while there are none.
pub fn idle_loop() -> ! {
    loop {
        if !yield_now() {
            scheduler().cpus[smp::this_cpu()] = Cpu::Halted;
            smp::release();
            trap::wait_for_interrupt();
            smp::acquire();
        }
    }
}

/// This CPU has the lock now. If it was halted, it's about to look for a thread.
pub fn cpu_is_awake() {
    let state = &mut scheduler().cpus[smp::this_cpu()];
    if *state == Cpu::Halted {
        *state = Cpu::Waking;
    }
}

/// Finds CPUs for the threads that are ready: halted ones, or else one that runs a thread
/// which can wait. This is only for when the lock becomes free, because until then this
/// CPU may still run some itself.
pub fn wake_cpus() {
    let scheduler = scheduler();
    let ready = scheduler.schedule.ready();
    if ready == 0 {
        scheduler.woke = false;
        return;
    }
    let cpus = &mut scheduler.cpus[..smp::count()];
    let waking = cpus.iter().filter(|cpu| **cpu == Cpu::Waking).count();
    let mut missing = ready.saturating_sub(waking);
    let halted = cpus.iter_mut().enumerate();
    for (cpu, state) in halted.filter(|(_, s)| **s == Cpu::Halted).take(missing) {
        *state = Cpu::Waking;
        smp::interrupt(cpu, trap::RESCHEDULE);
        missing -= 1;
    }
    if missing > 0 && scheduler.woke {
        // If there are more, the CPU that switches comes here next.
        scheduler.woke = preempt_for_next();
    }
}

/// Makes the CPU whose thread can wait best switch to the next one, if that one shouldn't
/// wait. Returns whether it did.
fn preempt_for_next() -> bool {
    count_all_cycles();
    let Some(next) = next_ready() else {
        return false;
    };
    let Scheduler {
        schedule,
        current,
        cpus,
        ..
    } = scheduler();
    let callers = ipc::callers();
    let busy = (0..smp::count()).filter(|cpu| cpus[*cpu] == Cpu::Busy);
    let Some(last) = schedule.last(busy.map(|cpu| current[cpu]), callers) else {
        return false;
    };
    if !schedule.preempts(next, last, callers) {
        return false;
    }
    let cpu = current.iter().position(|slot| *slot == last);
    // This can also be the same CPU. It gets the interrupt once it leaves the kernel.
    smp::interrupt(cpu.expect("a CPU runs it"), trap::RESCHEDULE);
    true
}

/// Makes the other CPUs switch threads, where one that waits should go first.
pub fn preempt_others() {
    count_all_cycles();
    let Some(next) = next_ready() else { return };
    let scheduler = scheduler();
    let callers = ipc::callers();
    let this = smp::this_cpu();
    for cpu in (0..smp::count()).filter(|cpu| *cpu != this) {
        let running = scheduler.current[cpu];
        if scheduler.cpus[cpu] == Cpu::Busy && scheduler.schedule.is_before(next, running, callers)
        {
            smp::interrupt(cpu, trap::RESCHEDULE);
        }
    }
}

/// Switches threads if one that waits should go before the current one.
pub fn reschedule() {
    let cpu = smp::this_cpu();
    if scheduler().cpus[cpu] == Cpu::Busy {
        count_cycles(cpu);
        let Some(next) = next_ready() else { return };
        let schedule = &scheduler().schedule;
        if !schedule.is_before(next, current(), ipc::callers()) {
            return;
        }
    }
    run_next();
}

/// Lets a thread wait for a CPU that slept.
fn make_ready(slot: usize) {
    let scheduler = scheduler();
    scheduler.threads[slot].state = State::Ready;
    scheduler.schedule.wake(slot);
    scheduler.woke = true;
}

/// The same for a new one.
fn make_ready_first(slot: usize) {
    let scheduler = scheduler();
    scheduler.threads[slot].state = State::Ready;
    scheduler.schedule.start(slot);
    scheduler.woke = true;
}

/// The thread that should get the next free CPU.
fn next_ready() -> Option<usize> {
    scheduler().schedule.next(ipc::callers())
}

/// Sets how urgent a thread is.
pub fn set_urgency(slot: usize, urgency: Urgency) {
    scheduler().schedule.set_urgency(slot, urgency);
}

pub fn urgency(slot: usize) -> Urgency {
    scheduler().schedule.urgency(slot)
}

/// Creates a kernel thread that runs `entry(argument)` and ends when that
/// returns. It starts with interrupts off, the next time the scheduler picks it.
/// Only works before [`crate::kernel::take_over`].
pub fn spawn(memory: &mut Memory, entry: Entry, argument: usize) -> Result<usize, SpawnError> {
    let free = |t: &Thread| matches!(t.state, State::Empty | State::Finished);
    let slot = threads()[..MAX_THREADS].iter().position(free);
    let slot = slot.ok_or(SpawnError::TooManyThreads)?;
    if threads()[slot].state == State::Empty {
        map_stack(memory, slot).map_err(|_| SpawnError::OutOfMemory)?;
    }
    let stack_pointer = prepare_stack(slot, entry, argument);
    let new = Thread {
        stack_pointer,
        ..Thread::EMPTY
    };
    fill_slot(slot, new);
    if slot != MAIN {
        scheduler().schedule.create(slot, MAIN);
    }
    make_ready_first(slot);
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
    let mut threads = threads()[..MAX_THREADS].iter();
    threads.position(|t| t.state == State::Empty)
}

/// Gives a slot to a new thread object, and maps the object as its stack.
pub fn create(kernel: &mut KernelSpace, slot: usize, object: ObjectId) {
    assert!(threads()[slot].state == State::Empty);
    for page in 0..STACK_PAGES {
        let frame = Frame::number(object.frame().index() + page as usize);
        let address = stack_bottom(slot) + page * FRAME_SIZE;
        // SAFETY: the object's frames are for this alone. `prepare_stacks` made sure that
        // there is a page table.
        unsafe { kernel.map_with_tables(address, frame, KernelAccess::ReadWrite) }
            .expect("mapping a kernel stack");
    }
    let new = Thread {
        state: State::New,
        object: Some(object),
        ..Thread::EMPTY
    };
    fill_slot(slot, new);
    scheduler().schedule.create(slot, current());
}

/// Removes a thread, whatever it is doing, also on another CPU. Returns the program,
/// whose objects it used, if it was started.
pub fn destroy(
    kernel: &mut KernelSpace,
    objects: &mut Objects,
    object: ObjectId,
) -> Option<Program> {
    let slot = find(object)?;
    assert!(slot != current(), "a thread can't destroy itself");
    if threads()[slot].state == State::Running {
        take_away(slot);
    }
    scheduler().schedule.leave(slot);
    ipc::thread_ended(objects, slot);
    let program = threads()[slot].program;
    let (cycles, cpu_time) = (threads()[slot].cycles, threads()[slot].cpu_time);
    threads()[slot] = Thread::EMPTY;
    while let Some(Thread {
        state: State::Empty,
        ..
    }) = used_threads().last()
    {
        scheduler().used -= 1;
    }
    // Its program still used that time.
    if let Some(space) = program.map(|program| program.space)
        && let Some(other) = used_threads().iter_mut().find(|t| t.is_in(space))
    {
        other.cycles += cycles;
        other.cpu_time = other.cpu_time.max(cpu_time);
    }
    for page in 0..STACK_PAGES {
        // SAFETY: the thread is gone, and isn't running now.
        unsafe { kernel.unmap(stack_bottom(slot) + page * FRAME_SIZE) };
    }
    smp::kernel_unmapped();
    program
}

/// Stops a thread that another CPU runs. The CPU goes on with its idle thread.
fn take_away(slot: usize) {
    let current = scheduler().current.iter();
    let cpu = current.take(smp::count()).position(|s| *s == slot);
    let cpu = cpu.expect("a running thread has a CPU");
    smp::make_leave(cpu);
    count_cycles(cpu);
    // It waits for the lock now, so it hasn't looked at these yet.
    scheduler().current[cpu] = idle_slot(cpu);
    scheduler().cpus[cpu] = Cpu::Waking;
}

/// Adds the time since the last call to the thread that the CPU ran.
fn count_cycles(cpu: usize) {
    let now = timer::cycles();
    let scheduler = scheduler();
    // Another CPU's counter can be a little ahead of this one's.
    let ran = now.saturating_sub(scheduler.since[cpu]);
    let slot = scheduler.current[cpu];
    scheduler.threads[slot].cycles += ran;
    if slot < MAX_THREADS {
        scheduler.schedule.charge(slot, ran, ipc::callers());
    }
    scheduler.since[cpu] = now;
}

fn count_all_cycles() {
    for cpu in 0..smp::count() {
        count_cycles(cpu);
    }
}

/// For how long CPUs had no thread to run, over all of them.
pub fn idle_cycles() -> u64 {
    count_all_cycles();
    threads()[MAX_THREADS..]
        .iter()
        .map(|idle| idle.cycles)
        .sum()
}

/// Call this before the current thread starts or stops working for another one, so that
/// the right ones pay for the time until now.
pub fn settle() {
    count_cycles(smp::this_cpu());
}

/// How long CPUs worked for the program that the thread belongs to, in microseconds.
/// This never goes down.
pub fn cpu_time(slot: usize) -> u64 {
    count_all_cycles();
    let space = program_of(slot).space;
    let (mut cycles, mut last) = (0, 0);
    for thread in used_threads().iter().filter(|thread| thread.is_in(space)) {
        cycles += thread.cycles;
        last = last.max(thread.cpu_time);
    }
    let time = timer::microseconds(cycles).max(last);
    threads()[slot].cpu_time = time;
    time
}

/// Makes the other CPUs that run threads in this address space forget what they know
/// about its pages.
pub fn flush_space(space: ObjectId) {
    let this = smp::this_cpu();
    let scheduler = scheduler();
    let uses = |cpu: &usize| {
        let thread = &scheduler.threads[scheduler.current[*cpu]];
        *cpu != this && thread.is_in(space)
    };
    smp::flush_others((0..smp::count()).filter(uses));
}

/// Sets the current thread's `fs` base.
pub fn set_thread_pointer(address: u64) -> Result<(), Error> {
    if !is_user_address(address) {
        return Err(Error::BadArgument);
    }
    threads()[current()].thread_pointer = address;
    cpu::set_thread_pointer(address);
    Ok(())
}

/// Lets the current thread handle its own page faults. See [`abi::ON_FAULT`].
pub fn on_fault(entry: u64, stack: u64) -> Result<(), Error> {
    if !is_user_address(entry) || !is_user_address(stack) {
        return Err(Error::BadArgument);
    }
    threads()[current()].on_fault = (entry != 0).then_some((entry, stack));
    Ok(())
}

/// Gives the current thread the second view of its memory, or the normal one. See
/// [`abi::SET_VIEW`].
pub fn set_view(number: u64) -> Result<(), Error> {
    let space = program().space;
    let view = match number {
        0 => None,
        1 => Some(kernel::with(|kernel| {
            kernel.view_of(space).ok_or(Error::BadArgument)
        })?),
        _ => return Err(Error::BadArgument),
    };
    let view = view.map(|view| view.frame().address());
    threads()[current()].view = view;
    // SAFETY: both have the same kernel half as every address space, and live as long as the
    // program has threads.
    unsafe { paging::activate(view.unwrap_or(space.frame().address())) };
    Ok(())
}

/// Handles a page fault that only comes from a page that the current thread's second view of
/// its memory doesn't have yet.
pub fn fill_view(fault: Fault) -> bool {
    let has_view = threads()[current()].view.is_some();
    let Some(address) = fault.address.filter(|_| has_view) else {
        return false;
    };
    // Bit 0 says that there was a page, but not for this.
    let was_missing = fault.error & 1 == 0;
    let space = program().space;
    kernel::with(|kernel| kernel.fill_view(space, address, was_missing))
}

/// Sends the current thread to where it handles page faults and other exceptions, if it does
/// that.
pub fn handle_fault(frame: &mut TrapFrame, fault: Fault) -> bool {
    let thread = &mut threads()[current()];
    let (Some((entry, stack)), None) = (thread.on_fault, &thread.fault) else {
        return false;
    };
    let (address, error) = match fault.address {
        Some(address) => (address, fault.error),
        None => (0, fault.error | fault.vector << 32),
    };
    thread.fault = Some((fault, *frame));
    // Whoever writes the handler expects normal flags, whatever they were.
    frame.rflags = process::FLAGS;
    (frame.rip, frame.rsp) = (entry, stack);
    let (rip, rsp) = thread
        .fault
        .as_ref()
        .map_or((0, 0), |(_, f)| (f.rip, f.rsp));
    (frame.rdi, frame.rsi, frame.rdx, frame.r10) = (address, error, rip, rsp);
    true
}

/// Ends the handling of a page fault, and returns the registers to go on with. See
/// [`abi::FAULT_DONE`].
pub fn fault_done(how: u64) -> Result<TrapFrame, Error> {
    let fault = &mut threads()[current()].fault;
    if how > 1 || fault.is_none() {
        return Err(Error::BadArgument);
    }
    let (fault, frame) = fault.take().expect("just checked");
    match how {
        0 => Ok(frame),
        _ => exit(ExitStatus::Killed(fault)),
    }
}

/// Makes a new thread ready to run a program.
pub fn start(object: ObjectId, program: Program) -> Result<(), Error> {
    let slot = find(object).ok_or(Error::BadHandle)?;
    if threads()[slot].state != State::New {
        return Err(Error::InUse);
    }
    let stack_pointer = prepare_stack(slot, process::enter, 0);
    let thread = &mut threads()[slot];
    thread.stack_pointer = stack_pointer;
    thread.program = Some(program);
    make_ready_first(slot);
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
        State::Ready | State::Running | State::Blocked => Progress::Running,
        State::Empty | State::New | State::Finished | State::Idle => Progress::NotStarted,
    })
}

/// Blocks the main thread until a program ends.
pub fn wait_for_end(object: ObjectId) -> ExitStatus {
    assert!(current() == MAIN);
    loop {
        if let Some(Progress::Ended(status)) = progress(object) {
            return status;
        }
        scheduler().awaited = Some(object);
        // `exit` wakes it. The result means nothing.
        let _ = block(NEVER);
    }
}

/// The slot of a thread object. It has none after a reset that destroyed the
/// thread but couldn't free the memory.
pub fn find(object: ObjectId) -> Option<usize> {
    let mut threads = used_threads().iter();
    threads.position(|t| t.object == Some(object))
}

/// The slot of a thread that a program may have started.
pub fn slot(object: ObjectId) -> Option<usize> {
    find(object).filter(|slot| threads()[*slot].program.is_some())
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
        if let Err(error) = memory.map_new_page(bottom + page * FRAME_SIZE, KernelAccess::ReadWrite)
        {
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
pub unsafe fn run_first() -> ! {
    let mut boot_stack_pointer = 0;
    trap::set_kernel_stack(stack_top(MAIN));
    assert!(next_ready() == Some(MAIN));
    scheduler().schedule.run(MAIN);
    scheduler().since[smp::this_cpu()] = timer::cycles();
    threads()[MAIN].state = State::Running;
    let stack_pointer = threads()[MAIN].stack_pointer;
    // SAFETY: the caller guarantees that the main thread is ready and never ran. The
    // boot stack's registers are saved but never restored.
    unsafe { switch(&raw mut boot_stack_pointer, stack_pointer) };
    unreachable!("nothing switches back to the boot stack");
}

/// Lets the threads that are ready go first, for about one turn. Returns with false if
/// there were none.
pub fn yield_now() -> bool {
    let current = current();
    if threads()[current].state == State::Running {
        settle();
        scheduler().schedule.yield_turn(current, ipc::callers());
    }
    run_next()
}

/// Lets the next ready thread run. Returns when it's this thread's turn again, with false
/// if no other thread was ready.
fn run_next() -> bool {
    let current = current();
    let next = match (next_ready(), threads()[current].state) {
        (None, State::Running | State::Idle) => return false,
        (None, _) => idle_slot(smp::this_cpu()),
        (Some(next), State::Running) => {
            // Before it waits, because the time until now can change its place.
            settle();
            scheduler().threads[current].state = State::Ready;
            scheduler().schedule.stop(current);
            next
        }
        (Some(next), _) => next,
    };
    switch_to(next);
    true
}

/// Saves the current thread, and resumes a ready one or this CPU's idle thread.
fn switch_to(next: usize) {
    let cpu = smp::this_cpu();
    let old = current();
    count_cycles(cpu);
    let state = match threads()[next].state {
        State::Ready => {
            scheduler().schedule.run(next);
            threads()[next].state = State::Running;
            Cpu::Busy
        }
        State::Idle if next == idle_slot(cpu) => Cpu::Waking,
        _ => unreachable!("switching to a thread that isn't ready"),
    };
    scheduler().cpus[cpu] = state;
    let scheduler = (&raw mut SCHEDULER).cast::<Scheduler>();
    // SAFETY: this CPU has the lock, as checked above, so nothing else is using the
    // scheduler. The references end before the switch, and the stack pointer of such a
    // thread always comes from `prepare_stack` or an earlier switch.
    unsafe {
        let threads = &(*scheduler).threads;
        assert!(next != old);
        let new_stack_pointer = threads[next].stack_pointer;
        let root = |slot: usize| match &threads[slot] {
            Thread {
                view: Some(view), ..
            } => *view,
            Thread {
                program: Some(program),
                ..
            } => program.space.frame().address(),
            _ => smp::kernel_root(),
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
        (*scheduler).current[cpu] = next;
        switch(
            &raw mut (*scheduler).threads[old].stack_pointer,
            new_stack_pointer,
        );
    }
}

pub fn current() -> usize {
    scheduler().current[smp::this_cpu()]
}

/// Stops the current thread until [`wake`], or until the clock reaches the tick
/// `deadline`, which is an error.
pub fn block(deadline: u64) -> Wake {
    set_blocked(deadline);
    run_next();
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
    if now < scheduler().earliest {
        return;
    }
    let mut earliest = NEVER;
    for slot in 0..scheduler().used {
        let thread = &threads()[slot];
        if thread.state != State::Blocked {
            continue;
        }
        if thread.deadline <= now {
            ipc::cancel(slot);
            wake(slot, Err(Error::TimedOut));
        } else {
            earliest = earliest.min(thread.deadline);
        }
    }
    scheduler().earliest = earliest;
}

fn set_blocked(deadline: u64) {
    let thread = &mut threads()[current()];
    thread.state = State::Blocked;
    thread.deadline = deadline;
    settle();
    scheduler().schedule.leave(current());
    let earliest = &mut scheduler().earliest;
    *earliest = deadline.min(*earliest);
}

fn wake_result() -> Wake {
    threads()[current()].wake
}

/// Makes a blocked thread ready, with the result of the syscall it blocked in.
pub fn wake(slot: usize, result: Wake) {
    let thread = &mut threads()[slot];
    assert!(thread.state == State::Blocked, "waking a running thread");
    thread.wake = result;
    make_ready(slot);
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
    kernel::with(|kernel| ipc::thread_ended(&mut kernel.objects, current));
    if let Some(watcher) = threads()[current].watcher {
        ipc::signal(watcher);
    }
    if threads()[current].object == scheduler().awaited {
        scheduler().awaited = None;
        wake(MAIN, Ok(()));
    }
    leave(State::Ended(status))
}

/// Ends the current kernel thread.
extern "C" fn finish() -> ! {
    leave(State::Finished)
}

/// The stack stays mapped, and nothing can reuse it before the switch, because
/// this CPU has the lock until then.
fn leave(state: State) -> ! {
    threads()[current()].state = state;
    scheduler().schedule.leave(current());
    run_next();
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
