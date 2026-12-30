//! `pthread.h`: more than one thread in a program.
//!
//! That needs a program that started with [`run`]. Its first thread never runs any of
//! the program's code. It waits for what happens outside, tells the others, and ends the
//! program as soon as one of them says so or crashes. In other programs, everything here
//! works, but there is only the one thread.
//!
//! Every thread has a notification of its own. Whoever changes something that another
//! one waits for notifies it, and it looks again. So waiting for a word in memory, as
//! Linux's `futex` does, needs nothing from the kernel.

use crate::{
    Local, connections, heap, lazy,
    lock::{self, hold, pause},
    news,
    posix::{EINVAL, ENOSYS, Time, set_errno},
    pty, tls,
};
use abi::{Error, FRAME_SIZE, THREAD_FRAMES, kind, rights};
use alloc::vec::Vec;
use core::{
    arch::asm,
    cell::{Cell, UnsafeCell},
    ffi::{c_char, c_int, c_void},
    num::NonZeroU32,
    ptr::{null, null_mut},
    sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering},
};
use rt::{
    Notification, clock, date_at_boot,
    object::{Status, copy, delete, make, make_region, reset, status, watch},
    syscall, yield_now,
};

const ESRCH: i32 = 3;
const EPERM: i32 = 1;
const ERANGE: i32 = 34;
pub const EAGAIN: i32 = 11;
const EBUSY: i32 = 16;
const EDEADLK: i32 = 35;
const ETIMEDOUT: i32 = 110;

/// Nothing else in a program uses addresses from here on. Each thread has a part of
/// it, and its stack ends where that does. What is below the stack stays unmapped, so
/// running over it ends the program. At the start is the one for page faults, see [`lazy`].
const STACKS: u64 = 0x30_0000_0000;
const STACK_ROOM: u64 = 64 << 20;
const MAX_THREADS: usize = 240;
const DEFAULT_STACK: usize = 256 << 10;
const FAULT_STACK: u64 = lazy::STACK as u64;
const SMALLEST_STACK: usize = 16 << 10;

/// What a thread knows about itself. It never moves.
pub struct Thread {
    errno: Cell<i32>,
    /// Counts from 1.
    number: usize,
    /// What it waits for.
    news: Notification,
    /// The same with a bit, which wakes it.
    bell: Notification,
    /// What it waits for now, for [`changed_for`]. Zero if it doesn't.
    looks: Cell<u64>,
    /// The word that it waits for, or null.
    word: Cell<*const u32>,
    /// What it has for each key.
    values: UnsafeCell<Vec<*const c_void>>,
    /// Its variables of each library that came after it, see [`libraries`](crate::libraries).
    pub variables: UnsafeCell<Vec<*mut u8>>,
    start: Option<extern "C" fn(*mut c_void) -> *mut c_void>,
    argument: *mut c_void,
    result: Cell<*mut c_void>,
    /// What to do first when it ends.
    cleanups: Cell<*mut Cleanup>,
    /// Counts up to 1 when the thread is done. Others can wait for this.
    is_done: AtomicU32,
    is_detached: Cell<bool>,
    /// The signals that it holds back.
    pub mask: Cell<u64>,
    slot: usize,
    stack: usize,
    /// Memory that it can use without the lock.
    pub cache: heap::Cache,
    /// Whether it writes code now instead of running it, see `minux/jit.h`.
    pub writes_code: Cell<bool>,
}

// SAFETY: threads of the program only use each other's parts with the lock.
unsafe impl Sync for Thread {}

impl Thread {
    const fn new(number: usize) -> Self {
        Self {
            errno: Cell::new(0),
            number,
            news: Notification(0),
            bell: Notification(0),
            looks: Cell::new(0),
            word: Cell::new(null()),
            values: UnsafeCell::new(Vec::new()),
            variables: UnsafeCell::new(Vec::new()),
            start: None,
            argument: null_mut(),
            result: Cell::new(null_mut()),
            cleanups: Cell::new(null_mut()),
            is_done: AtomicU32::new(0),
            is_detached: Cell::new(false),
            mask: Cell::new(0),
            slot: usize::MAX,
            stack: 0,
            cache: heap::Cache::new(),
            writes_code: Cell::new(false),
        }
    }
}

/// The first thread.
pub static FIRST: Thread = Thread::new(1);

/// What the kernel has for a thread: its notification, a copy that wakes it, and the
/// thread itself.
type Handles = [u64; 3];
const NEWS: usize = 0;
const BELL: usize = 1;
const THREAD: usize = 2;
const NONE: u64 = u64::MAX;

/// The memory for one thread, which the next one uses again.
struct Slot {
    region: u64,
    /// How much of its stack is mapped, from the end.
    mapped: u64,
    /// The thread that has it.
    thread: *const Thread,
    handles: Handles,
}

static SLOTS: Local<Vec<Slot>> = Local::new(Vec::new());
/// The thread that runs `main`.
pub const MAIN: usize = 2;
static NEXT_NUMBER: Local<usize> = Local::new(MAIN);
/// Those that clean up what a thread has for a key. None if the key is free.
static KEYS: Local<Vec<Option<Destructor>>> = Local::new(Vec::new());

/// The notification of the first thread, once for each reason.
static THREAD_ENDED: Local<u64> = Local::new(0);
static FIRST_NEEDED: Local<u64> = Local::new(0);

type Destructor = Option<unsafe extern "C" fn(*mut c_void)>;

/// The exit code plus one, once a thread wants the program to end.
static EXIT: AtomicU64 = AtomicU64::new(0);

/// The thread that calls this.
pub fn current() -> &'static Thread {
    if !lock::is_on() {
        return &FIRST;
    }
    let pointer: *const Thread;
    // SAFETY: every thread sets its pointer before anything else, and [`tls::fill`]
    // writes this behind it.
    unsafe {
        asm!("mov {}, fs:[8]", out(reg) pointer, options(nostack, readonly, preserves_flags));
        &*pointer
    }
}

/// What `fs` points to. Every thread but the first one has its variables before that.
pub fn pointer() -> usize {
    let pointer;
    // SAFETY: [`tls::fill`] writes this there.
    unsafe {
        asm!("mov {}, fs:[0]", out(reg) pointer, options(nostack, readonly, preserves_flags));
    }
    pointer
}

pub fn number() -> usize {
    current().number
}

/// The thread's own place among those that wait for the lock. The first one has the last.
pub fn place() -> usize {
    current().slot.min(lock::PLACES - 1)
}
const _: () = assert!(MAX_THREADS < lock::PLACES);

/// How large the stack of the thread is that runs `main`.
pub fn main_stack() -> usize {
    let mut size = 64 << 10;
    for_all(|thread| {
        if thread.number == MAIN {
            size = thread.stack;
        }
    });
    size
}

/// The signals that the thread which runs `main` holds back. That's the one that gets
/// them.
pub fn main_mask() -> u64 {
    if !lock::is_on() {
        return FIRST.mask.get();
    }
    // It's the first in the list, as long as it's there.
    let mut mask = None;
    for_all(|thread| {
        if thread.number == MAIN {
            mask = Some(thread.mask.get());
        }
    });
    mask.unwrap_or(0)
}

pub fn errno() -> *mut i32 {
    current().errno.as_ptr()
}

/// Runs `f` for all threads that someone started, and that didn't end. The caller must
/// hold the lock.
fn for_all(mut f: impl FnMut(&Thread)) {
    SLOTS.with(|slots| {
        for slot in slots.iter().filter(|slot| !slot.thread.is_null()) {
            // SAFETY: it stays until its slot is free.
            f(unsafe { &*slot.thread });
        }
    });
}

/// Everything that isn't only about this program's own memory: windows, the network, pipes,
/// other programs and so on.
pub const OUTSIDE: u64 = 1 << 63;

/// The bit for one of the things that only change when a thread of this program uses them.
/// Two of them can have the same. Then threads look once too often.
pub fn bit_for<T>(what: *const T) -> u64 {
    1 << ((what as u64 >> 4).wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 32) % 63
}

/// Wakes all threads that wait for something [`OUTSIDE`] in [`crate::events`]. They look
/// again.
pub fn changed() {
    changed_for(OUTSIDE);
}

/// Wakes only those that wait for one of these things. With many threads, waking all would
/// take longer than what they do.
pub fn changed_for(bits: u64) {
    if bits != 0 && lock::is_on() {
        let _lock = hold();
        for_all(|thread| {
            if thread.looks.get() & bits != 0 {
                thread.looks.set(0);
                let _ = thread.bell.notify();
            }
        });
    }
}

/// Waits until [`changed_for`] one of these things, at most this many milliseconds. It can
/// return early. The caller must hold the lock, which others can get meanwhile.
pub fn wait_for_change(bits: u64, limit: Option<u64>) {
    let this = current();
    this.looks.set(bits);
    sleep(this, limit);
    this.looks.set(0);
}

fn sleep(this: &Thread, limit: Option<u64>) {
    let _paused = pause();
    // If it's too late, that's fine too, and nothing else can go wrong.
    let _ = match limit {
        None => this.news.wait(),
        Some(limit) => {
            let limit = u32::try_from(limit.max(1)).unwrap_or(u32::MAX);
            this.news
                .wait_for(NonZeroU32::new(limit).expect("it's at least 1"))
        }
    };
}

// Words in memory.

/// Waits until [`wake`] for this word, unless it has another value. Returns 0 or why it
/// stopped. The end is a time of [`clock`].
///
/// # Safety
/// `word` must be valid.
pub unsafe fn wait_for_word(word: *const u32, value: u32, end: Option<u64>) -> i32 {
    let _lock = hold();
    let this = current();
    // SAFETY: the caller guarantees it.
    if unsafe { word.read_volatile() } != value {
        return EAGAIN;
    }
    if !lock::is_on() && end.is_none() {
        panic!("the only thread waits for another");
    }
    this.word.set(word);
    loop {
        let limit = match end {
            None => None,
            Some(end) => match end.saturating_sub(clock()) {
                0 => {
                    this.word.set(null());
                    return ETIMEDOUT;
                }
                limit => Some(limit),
            },
        };
        if lock::is_on() {
            sleep(this, limit);
        } else {
            rt::sleep(limit.unwrap_or(0));
        }
        if this.word.get().is_null() {
            return 0;
        }
    }
}

/// Wakes at most this many threads that wait for the word. Returns how many.
pub fn wake(word: *const u32, most: u32) -> u32 {
    if !lock::is_on() {
        return 0;
    }
    let _lock = hold();
    let mut count = 0;
    for_all(|thread| {
        if count < most && thread.word.get() == word {
            thread.word.set(null());
            let _ = thread.bell.notify();
            count += 1;
        }
    });
    count
}

/// Waits while the word has this value.
fn wait_while(word: &AtomicU32, value: u32) {
    while word.load(Ordering::Acquire) == value {
        // SAFETY: it's a reference.
        unsafe { wait_for_word(word.as_ptr(), value, None) };
    }
}

// Starting and ending.

/// Finds or makes a slot with a stack of at least this size.
fn take_slot(stack: u64) -> Result<usize, Error> {
    clean_up();
    let free = SLOTS.with(|slots| slots.iter().position(|slot| slot.thread.is_null()));
    let number = match free {
        Some(number) => number,
        None => {
            let (_, memory) = heap::source();
            if SLOTS.with(|slots| slots.len()) == MAX_THREADS {
                return Err(Error::TooManyThreads);
            }
            let bottom = STACKS + SLOTS.with(|slots| slots.len()) as u64 * STACK_ROOM;
            if lazy::is_on() {
                for page in (0..FAULT_STACK).step_by(FRAME_SIZE as usize) {
                    heap::add_page_at(bottom + page)?;
                }
            }
            // The region can't use one frame itself, and there is the notification.
            let region = make_region(memory, THREAD_FRAMES + 2)?;
            lock::make_bed(SLOTS.with(|slots| slots.len()), memory)?;
            SLOTS.with(|slots| {
                slots.push(Slot {
                    region,
                    mapped: 0,
                    thread: null(),
                    handles: [NONE; 3],
                });
                slots.len() - 1
            })
        }
    };
    let top = STACKS + (number as u64 + 1) * STACK_ROOM;
    loop {
        let mapped = SLOTS.with(|slots| slots[number].mapped);
        if mapped >= stack {
            return Ok(number);
        }
        heap::add_page_at(top - mapped - FRAME_SIZE)?;
        SLOTS.with(|slots| slots[number].mapped += FRAME_SIZE);
    }
}

/// Frees what threads left behind that nobody waits for.
fn clean_up() {
    let count = SLOTS.with(|slots| slots.len());
    for number in 0..count {
        let done = SLOTS.with(|slots| {
            // SAFETY: it stays until its slot is free.
            let thread = unsafe { slots[number].thread.as_ref() };
            thread.is_some_and(|t| t.is_detached.get() && t.is_done.load(Ordering::Acquire) == 1)
        });
        if done {
            free_slot(number);
        }
    }
}

/// The thread must be done, which means that it's about to end.
fn free_slot(number: usize) {
    let (region, handles) = SLOTS.with(|slots| (slots[number].region, slots[number].handles));
    while status(handles[THREAD]) == Ok(Status::Running) {
        let _paused = pause();
        yield_now();
    }
    free(region, handles);
    SLOTS.with(|slots| slots[number].thread = null());
}

/// Gives back what the kernel has for a thread that doesn't run.
fn free(region: u64, handles: Handles) {
    for handle in handles.into_iter().filter(|handle| *handle != NONE) {
        let _ = delete(handle);
    }
    // Nothing outside of the program ever gets a capability to it.
    let _ = reset(region);
}

type Start = extern "C" fn(*mut c_void) -> *mut c_void;

/// Starts a thread, and returns what `pthread_t` is.
fn start(
    function: Start,
    argument: *mut c_void,
    stack: usize,
    is_detached: bool,
) -> Result<*const Thread, Error> {
    let _lock = hold();
    let size = tls::size() + size_of::<Thread>() + 256;
    let stack = stack
        .max(SMALLEST_STACK)
        .next_multiple_of(FRAME_SIZE as usize);
    let all = (stack + size).next_multiple_of(FRAME_SIZE as usize) as u64;
    if all >= STACK_ROOM - 2 * FAULT_STACK {
        return Err(Error::OutOfMemory);
    }
    let slot = take_slot(all)?;
    let region = SLOTS.with(|slots| slots[slot].region);
    let mut handles = [NONE; 3];
    let result = (|| {
        handles[NEWS] = make(region, kind::NOTIFICATION)?;
        handles[BELL] = copy(handles[NEWS], rights::SEND, 1)?;
        handles[THREAD] = make(region, kind::THREAD)?;
        watch(handles[THREAD], THREAD_ENDED.with(|ended| *ended))
    })();
    result.inspect_err(|_| free(region, handles))?;
    let number = NEXT_NUMBER.with(|next| {
        *next += 1;
        *next - 1
    });
    let top = STACKS as usize + (slot + 1) * STACK_ROOM as usize;
    let place = (top - size_of::<Thread>()) & !63;
    let this = place as *mut Thread;
    // SAFETY: that memory is mapped, and only for this thread. The variables go below.
    let pointer = unsafe {
        this.write(Thread {
            news: Notification(handles[NEWS]),
            bell: Notification(handles[BELL]),
            start: Some(function),
            argument,
            is_detached: Cell::new(is_detached),
            mask: Cell::new(current().mask.get()),
            slot,
            stack,
            ..Thread::new(number)
        });
        tls::fill(place, this)
    };
    let stack_top = tls::start(pointer) & !15;
    SLOTS.with(|slots| {
        slots[slot].thread = this;
        slots[slot].handles = handles;
    });
    let (space, _) = heap::source();
    let arguments = [
        handles[THREAD],
        space,
        abi::OWN_TABLE,
        begin as *const () as u64,
        // As if it had been called.
        stack_top as u64 - 8,
        pointer as u64,
    ];
    // SAFETY: the thread runs `begin` on a stack of its own.
    if let Err(error) = unsafe { syscall(abi::START, arguments) } {
        free(region, handles);
        SLOTS.with(|slots| slots[slot].thread = null());
        return Err(error);
    }
    Ok(this)
}

extern "C" fn begin(pointer: u64) -> ! {
    // SAFETY: `start` filled it for this thread.
    let result = unsafe { syscall(abi::SET_THREAD_POINTER, [pointer, 0, 0, 0, 0, 0]) };
    result.expect("the address is fine");
    let this = current();
    if lazy::is_on() {
        let bottom = STACKS + this.slot as u64 * STACK_ROOM;
        let result = lazy::handle_faults((bottom + FAULT_STACK) as usize);
        result.expect("the addresses are fine");
    }
    let start = this.start.expect("`start` set it");
    pthread_exit(start(this.argument))
}

/// Starts the program's real first thread, which runs `main`, and looks after the
/// program until it ends. Call this once, from the only thread.
pub fn run(main: Start, argument: *mut c_void, stack: usize) -> Error {
    let result = (|| {
        let news = news::notification()?;
        let ended = copy(news.0, rights::SEND, news::THREAD_ENDED)?;
        THREAD_ENDED.with(|this| *this = ended);
        let needed = copy(news.0, rights::SEND, news::FIRST_NEEDED)?;
        FIRST_NEEDED.with(|this| *this = needed);
        Ok(news)
    })();
    let news = match result {
        Ok(news) => news,
        Err(error) => return error,
    };
    if let Err(error) = lock::make_bed(lock::PLACES - 1, heap::source().1) {
        return error;
    }
    lock::turn_on();
    if let Err(error) = start(main, argument, stack, true) {
        return error;
    }
    loop {
        let what = pty::wait_beside_threads(news);
        match EXIT.load(Ordering::Acquire) {
            0 => {}
            code => rt::exit(code - 1),
        }
        let _lock = hold();
        if what & news::THREAD_ENDED != 0
            && let Some(code) = crash()
        {
            rt::exit(code);
        }
        news::handle(what);
        changed();
    }
}

/// Has the first thread look at everything again.
pub fn wake_first() {
    if lock::is_on() {
        let _ = Notification(FIRST_NEEDED.with(|news| *news)).notify();
    }
}

/// Whether a thread was killed, as an exit code. The kernel has already logged why.
fn crash() -> Option<u64> {
    const SEGMENTATION_FAULT: u64 = 128 + 11;
    SLOTS.with(|slots| {
        let mut slots = slots.iter().filter(|slot| !slot.thread.is_null());
        let is_killed =
            |slot: &Slot| matches!(status(slot.handles[THREAD]), Ok(Status::Killed { .. }));
        slots.any(is_killed).then_some(SEGMENTATION_FAULT)
    })
}

/// Ends the program, from any thread.
pub fn end_program(code: u64) -> ! {
    if !lock::is_on() || current().number == 1 {
        rt::exit(code);
    }
    EXIT.store(code + 1, Ordering::Release);
    let _ = Notification(FIRST_NEEDED.with(|news| *news)).notify();
    loop {
        rt::sleep(1000);
    }
}

/// `pthread_attr_t`, which has 56 bytes.
#[repr(C)]
struct Attributes {
    stack: usize,
    /// For `pthread_attr_getstack`.
    stack_start: usize,
    guard: usize,
    is_detached: i32,
    unused: [i32; 7],
}

const _: () = assert!(size_of::<Attributes>() == 56);

/// # Safety
/// `new` must be valid for a write, `attributes` null or from `pthread_attr_init`, and
/// `function` a C function.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_create(
    new: *mut *const Thread,
    attributes: *const Attributes,
    function: Start,
    argument: *mut c_void,
) -> i32 {
    if !lock::is_on() {
        return EAGAIN;
    }
    // SAFETY: the caller guarantees it.
    let (stack, is_detached) = match unsafe { attributes.as_ref() } {
        Some(attributes) => (attributes.stack, attributes.is_detached != 0),
        None => (DEFAULT_STACK, false),
    };
    let _lock = hold();
    if connections::needs_thread() {
        match start(connections::listen_alone, null_mut(), DEFAULT_STACK, true) {
            Ok(_) => connections::has_thread(),
            Err(_) => return EAGAIN,
        }
    }
    match start(function, argument, stack, is_detached) {
        Ok(thread) => {
            // SAFETY: as above.
            unsafe { new.write(thread) };
            0
        }
        Err(_) => EAGAIN,
    }
}

/// `struct minux_cleanup`, on the stack of its thread.
#[repr(C)]
struct Cleanup {
    function: unsafe extern "C" fn(*mut c_void),
    argument: *mut c_void,
    next: *mut Cleanup,
}

/// # Safety
/// `cleanup` must stay valid until [`_pthread_cleanup_pop`] takes it back.
#[unsafe(no_mangle)]
unsafe extern "C" fn _pthread_cleanup_push(cleanup: *mut Cleanup) {
    let last = &current().cleanups;
    // SAFETY: the caller guarantees it.
    unsafe { (*cleanup).next = last.get() };
    last.set(cleanup);
}

/// # Safety
/// `cleanup` must be the last one that was pushed. If it runs, its function must take its
/// argument.
#[unsafe(no_mangle)]
unsafe extern "C" fn _pthread_cleanup_pop(cleanup: *mut Cleanup, run: i32) {
    // SAFETY: the caller guarantees it.
    unsafe {
        current().cleanups.set((*cleanup).next);
        if run != 0 {
            ((*cleanup).function)((*cleanup).argument);
        }
    }
}

/// Nothing can cancel a thread.
#[unsafe(no_mangle)]
extern "C" fn pthread_testcancel() {}

#[unsafe(no_mangle)]
extern "C" fn pthread_exit(result: *mut c_void) -> ! {
    let this = current();
    while !this.cleanups.get().is_null() {
        // SAFETY: the stack that it's on is still there.
        unsafe { _pthread_cleanup_pop(this.cleanups.get(), 1) };
    }
    // A function that cleans up may set new values.
    for _ in 0..4 {
        let mut key = 0;
        while let Some((clean_up, value)) = next_value(this, &mut key) {
            // SAFETY: the function is for values of this key.
            unsafe { clean_up(value) };
        }
        if key == 0 {
            break;
        }
    }
    if this.number == 1 {
        end_program(0);
    }
    {
        let _lock = hold();
        // SAFETY: only this thread uses them.
        unsafe {
            drop(core::mem::take(&mut *this.values.get()));
            for block in core::mem::take(&mut *this.variables.get()) {
                heap::free(block);
            }
        }
        this.result.set(result);
        // Nothing after this uses the heap.
        this.cache.empty();
    }
    this.is_done.store(1, Ordering::Release);
    wake(this.is_done.as_ptr(), u32::MAX);
    rt::exit(0)
}

/// Takes the next value that needs cleaning up, from this key on.
fn next_value(
    this: &Thread,
    key: &mut usize,
) -> Option<(unsafe extern "C" fn(*mut c_void), *mut c_void)> {
    let _lock = hold();
    // SAFETY: only this thread uses them, and not while this has the reference.
    let values = unsafe { &mut *this.values.get() };
    while let Some(value) = values.get_mut(*key) {
        let clean_up = KEYS.with(|keys| keys.get(*key).copied().flatten().flatten());
        *key += 1;
        let value = core::mem::replace(value, null());
        if let Some(clean_up) = clean_up
            && !value.is_null()
        {
            return Some((clean_up, value.cast_mut()));
        }
    }
    None
}

/// # Safety
/// `thread` must be one that nobody joined or detached, and `result` null or valid for
/// a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_join(thread: *const Thread, result: *mut *mut c_void) -> i32 {
    // SAFETY: the caller guarantees it.
    let thread = unsafe { &*thread };
    if thread.number == current().number {
        return EDEADLK;
    }
    wait_while(&thread.is_done, 0);
    let _lock = hold();
    if !result.is_null() {
        // SAFETY: as above.
        unsafe { result.write(thread.result.get()) };
    }
    free_slot(thread.slot);
    0
}

/// # Safety
/// As for [`pthread_join`].
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_detach(thread: *const Thread) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { &*thread }.is_detached.set(true);
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_self() -> *const Thread {
    current()
}

#[unsafe(no_mangle)]
extern "C" fn pthread_equal(a: *const Thread, b: *const Thread) -> i32 {
    (a == b).into()
}

/// Names are only for debuggers.
#[unsafe(no_mangle)]
extern "C" fn pthread_setname_np(_thread: *const Thread, _name: *const c_char) -> i32 {
    0
}

/// # Safety
/// `result` must be valid for `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_getname_np(
    _thread: *const Thread,
    result: *mut c_char,
    size: usize,
) -> i32 {
    if size == 0 {
        return ERANGE;
    }
    // SAFETY: the caller guarantees it.
    unsafe { result.write(0) };
    0
}

/// `SCHED_OTHER`, the only kind that there is.
const OTHER: i32 = 0;

#[unsafe(no_mangle)]
extern "C" fn sched_get_priority_min(_kind: i32) -> i32 {
    0
}

#[unsafe(no_mangle)]
extern "C" fn sched_get_priority_max(_kind: i32) -> i32 {
    0
}

#[unsafe(no_mangle)]
extern "C" fn sched_getscheduler(_thread: i32) -> i32 {
    OTHER
}

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn sched_getparam(_thread: i32, result: *mut i32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { result.write(0) };
    0
}

/// # Safety
/// `priority` must be valid for a read.
#[unsafe(no_mangle)]
unsafe extern "C" fn sched_setscheduler(_thread: i32, kind: i32, priority: *const i32) -> i32 {
    // SAFETY: the caller guarantees it.
    match (kind, unsafe { priority.read() }) {
        (OTHER, 0) => 0,
        _ => set_errno(EPERM),
    }
}

/// # Safety
/// `kind` and `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_getschedparam(
    _thread: *const Thread,
    kind: *mut i32,
    result: *mut i32,
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe {
        kind.write(OTHER);
        result.write(0);
    }
    0
}

/// # Safety
/// `priority` must be valid for a read.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_setschedparam(
    _thread: *const Thread,
    kind: i32,
    priority: *const i32,
) -> i32 {
    // SAFETY: the caller guarantees it.
    match (kind, unsafe { priority.read() }) {
        (OTHER, 0) => 0,
        _ => EPERM,
    }
}

#[unsafe(no_mangle)]
extern "C" fn sched_yield() -> i32 {
    yield_now();
    0
}

/// The kernel doesn't say it.
#[unsafe(no_mangle)]
extern "C" fn sched_getcpu() -> i32 {
    set_errno(ENOSYS)
}

/// All of them, since nothing ties a thread to one. Rust's standard library asks this.
///
/// # Safety
/// `result` must be valid for a write of `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn sched_getaffinity(_thread: i32, size: usize, result: *mut u8) -> i32 {
    // The kernel of other systems writes whole numbers of 64 bits.
    if size == 0 || !size.is_multiple_of(8) {
        return set_errno(EINVAL);
    }
    // SAFETY: the caller guarantees it, and each CPU has its bit in there.
    unsafe {
        result.write_bytes(0, size);
        for cpu in 0..rt::cpus().min(size * 8) {
            *result.add(cpu / 8) |= 1 << (cpu % 8);
        }
    }
    0
}

/// # Safety
/// `attributes` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_attr_init(attributes: *mut Attributes) -> i32 {
    let new = Attributes {
        stack: DEFAULT_STACK,
        stack_start: 0,
        guard: FRAME_SIZE as usize,
        is_detached: 0,
        unused: [0; 7],
    };
    // SAFETY: the caller guarantees it.
    unsafe { attributes.write(new) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_attr_destroy(_attributes: *mut Attributes) -> i32 {
    0
}

/// # Safety
/// `attributes` must come from `pthread_attr_init`.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_attr_setstacksize(attributes: *mut Attributes, size: usize) -> i32 {
    if size < 2048 || size as u64 >= STACK_ROOM / 2 {
        return EINVAL;
    }
    // SAFETY: the caller guarantees it.
    unsafe { (*attributes).stack = size };
    0
}

/// # Safety
/// As for [`pthread_attr_setstacksize`], and `size` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_attr_getstacksize(
    attributes: *const Attributes,
    size: *mut usize,
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { size.write((*attributes).stack) };
    0
}

/// # Safety
/// As for [`pthread_attr_setstacksize`].
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_attr_setdetachstate(attributes: *mut Attributes, state: c_int) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*attributes).is_detached = state };
    0
}

/// # Safety
/// As for [`pthread_attr_setstacksize`], and `state` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_attr_getdetachstate(
    attributes: *const Attributes,
    state: *mut c_int,
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { state.write((*attributes).is_detached) };
    0
}

/// There is always unmapped memory below a stack, much more than anyone asks for.
///
/// # Safety
/// As for [`pthread_attr_setstacksize`].
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_attr_setguardsize(attributes: *mut Attributes, size: usize) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*attributes).guard = size };
    0
}

/// # Safety
/// As for [`pthread_attr_setstacksize`], and `size` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_attr_getguardsize(
    attributes: *const Attributes,
    size: *mut usize,
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { size.write((*attributes).guard) };
    0
}

/// # Safety
/// `attributes` must come from [`pthread_getattr_np`], and the others be valid for a
/// write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_attr_getstack(
    attributes: *const Attributes,
    start: *mut usize,
    size: *mut usize,
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe {
        start.write((*attributes).stack_start);
        size.write((*attributes).stack);
    }
    0
}

/// # Safety
/// `thread` must be a thread, and `attributes` valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_getattr_np(thread: *const Thread, attributes: *mut Attributes) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe {
        let thread = &*thread;
        if thread.stack == 0 {
            return ESRCH;
        }
        pthread_attr_init(attributes);
        let end = (thread as *const Thread as usize).next_multiple_of(FRAME_SIZE as usize);
        (*attributes).stack = thread.stack;
        (*attributes).stack_start = end - thread.stack;
        (*attributes).is_detached = thread.is_detached.get().into();
    }
    0
}

// Values for each thread.

/// # Safety
/// `key` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_key_create(key: *mut u32, clean_up: Destructor) -> i32 {
    let new = KEYS.with(|keys| match keys.iter().position(Option::is_none) {
        Some(free) => {
            keys[free] = Some(clean_up);
            free
        }
        None => {
            keys.push(Some(clean_up));
            keys.len() - 1
        }
    });
    // SAFETY: the caller guarantees it.
    unsafe { key.write(new as u32) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_key_delete(key: u32) -> i32 {
    let _lock = hold();
    let forget = |thread: &Thread| {
        // SAFETY: nobody has a reference to them while someone else has the lock.
        if let Some(value) = unsafe { &mut *thread.values.get() }.get_mut(key as usize) {
            *value = null();
        }
    };
    if lock::is_on() {
        for_all(forget);
    } else {
        forget(&FIRST);
    }
    KEYS.with(|keys| match keys.get_mut(key as usize) {
        Some(key) => {
            *key = None;
            0
        }
        None => EINVAL,
    })
}

#[unsafe(no_mangle)]
extern "C" fn pthread_setspecific(key: u32, value: *const c_void) -> i32 {
    let _lock = hold();
    let key = key as usize;
    if !KEYS.with(|keys| matches!(keys.get(key), Some(Some(_)))) {
        return EINVAL;
    }
    // SAFETY: only this thread uses them, except with the lock.
    let values = unsafe { &mut *current().values.get() };
    if values.len() <= key {
        values.resize(key + 1, null());
    }
    values[key] = value;
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_getspecific(key: u32) -> *const c_void {
    // SAFETY: only this thread changes them, except for one that deletes the key.
    let values = unsafe { &*current().values.get() };
    values.get(key as usize).copied().unwrap_or(null())
}

/// # Safety
/// `once` must be valid, and `f` a C function.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_once(once: *mut u32, f: extern "C" fn()) -> i32 {
    const RUNNING: u32 = 1;
    const DONE: u32 = 2;
    // SAFETY: the caller guarantees it.
    let once = unsafe { AtomicU32::from_ptr(once) };
    match once.compare_exchange(0, RUNNING, Ordering::Acquire, Ordering::Acquire) {
        Ok(_) => {
            f();
            once.store(DONE, Ordering::Release);
            wake(once.as_ptr(), u32::MAX);
        }
        Err(_) => wait_while(once, RUNNING),
    }
    0
}

/// Nothing ever forks.
#[unsafe(no_mangle)]
extern "C" fn pthread_atfork(
    _prepare: *const c_void,
    _parent: *const c_void,
    _child: *const c_void,
) -> i32 {
    0
}

// Mutexes.

const FREE: u32 = 0;
const TAKEN: u32 = 1;
/// Taken, and someone waits.
const WANTED: u32 = 2;

/// Waits until it could take the word. Returns false if it's too late.
fn take(word: &AtomicU32, end: Option<u64>) -> bool {
    if word
        .compare_exchange(FREE, TAKEN, Ordering::Acquire, Ordering::Relaxed)
        .is_ok()
    {
        return true;
    }
    while word.swap(WANTED, Ordering::Acquire) != FREE {
        // SAFETY: it's a reference.
        if unsafe { wait_for_word(word.as_ptr(), WANTED, end) } == ETIMEDOUT {
            return false;
        }
    }
    true
}

fn give(word: &AtomicU32) {
    if word.swap(FREE, Ordering::Release) == WANTED {
        wake(word.as_ptr(), 1);
    }
}

/// `pthread_mutex_t`, which has 40 bytes. All zeros is a normal one.
#[repr(C)]
struct Mutex {
    kind: i32,
    word: AtomicU32,
    /// The number of the thread that has it, for the kinds that need that.
    owner: AtomicU64,
    times: Cell<u64>,
    unused: [u64; 2],
}

const _: () = assert!(size_of::<Mutex>() == 40);

const RECURSIVE: i32 = 1;
const CHECKED: i32 = 2;

impl Mutex {
    fn lock(&self, end: Option<u64>, waits: bool) -> i32 {
        let this = number() as u64;
        if self.kind != 0 && self.owner.load(Ordering::Relaxed) == this {
            if self.kind != RECURSIVE {
                return if waits { EDEADLK } else { EBUSY };
            }
            self.times.set(self.times.get() + 1);
            return 0;
        }
        let taken = if waits {
            take(&self.word, end)
        } else {
            self.word
                .compare_exchange(FREE, TAKEN, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        };
        match taken {
            true => {
                self.owner.store(this, Ordering::Relaxed);
                0
            }
            false if waits => ETIMEDOUT,
            false => EBUSY,
        }
    }

    fn unlock(&self) -> i32 {
        if self.kind != 0 && self.owner.load(Ordering::Relaxed) != number() as u64 {
            return EPERM;
        }
        if self.times.get() > 0 {
            self.times.set(self.times.get() - 1);
            return 0;
        }
        self.owner.store(0, Ordering::Relaxed);
        give(&self.word);
        0
    }
}

/// When a time of any clock is, on ours. The others start in 1970, so theirs are much
/// larger.
pub fn since_boot(time: u64) -> u64 {
    time.checked_sub(date_at_boot() * 1000).unwrap_or(time)
}

/// The same for what C code has.
///
/// # Safety
/// `time` must be null or valid.
unsafe fn end_at(time: *const Time) -> Result<Option<u64>, i32> {
    // SAFETY: the caller guarantees it.
    match unsafe { time.as_ref() } {
        None => Ok(None),
        Some(time) => time.milliseconds().map(since_boot).map(Some).ok_or(EINVAL),
    }
}

/// # Safety
/// `mutex` must be valid for a write, and `kind` null or valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_mutex_init(mutex: *mut Mutex, kind: *const i32) -> i32 {
    let new = Mutex {
        // SAFETY: the caller guarantees it.
        kind: unsafe { kind.as_ref() }.copied().unwrap_or(0),
        word: AtomicU32::new(FREE),
        owner: AtomicU64::new(0),
        times: Cell::new(0),
        unused: [0; 2],
    };
    // SAFETY: as above.
    unsafe { mutex.write(new) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_mutex_destroy(_mutex: *mut Mutex) -> i32 {
    0
}

/// # Safety
/// `mutex` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_mutex_lock(mutex: *const Mutex) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { &*mutex }.lock(None, true)
}

/// # Safety
/// `mutex` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_mutex_trylock(mutex: *const Mutex) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { &*mutex }.lock(None, false)
}

/// # Safety
/// `mutex` must be one, and `end` valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_mutex_timedlock(mutex: *const Mutex, end: *const Time) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe {
        match end_at(end) {
            Ok(end) => (*mutex).lock(end, true),
            Err(error) => error,
        }
    }
}

/// # Safety
/// `mutex` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_mutex_unlock(mutex: *const Mutex) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { &*mutex }.unlock()
}

/// # Safety
/// `kind` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_mutexattr_init(kind: *mut i32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { kind.write(0) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_mutexattr_destroy(_kind: *mut i32) -> i32 {
    0
}

/// # Safety
/// `attributes` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_mutexattr_settype(attributes: *mut i32, kind: i32) -> i32 {
    if !(0..=CHECKED).contains(&kind) {
        return EINVAL;
    }
    // SAFETY: the caller guarantees it.
    unsafe { attributes.write(kind) };
    0
}

/// # Safety
/// Both must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_mutexattr_gettype(attributes: *const i32, kind: *mut i32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { kind.write(attributes.read()) };
    0
}

// Condition variables. The word counts how often someone signaled.

/// # Safety
/// `clock` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_condattr_init(clock: *mut c_int) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { clock.write(0) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_condattr_destroy(_attributes: *mut c_int) -> i32 {
    0
}

/// Times say themselves which clock they are of, see [`since_boot`], so this only
/// remembers it.
///
/// # Safety
/// `attributes` must come from [`pthread_condattr_init`].
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_condattr_setclock(attributes: *mut c_int, clock: c_int) -> i32 {
    // Those that count how long something ran can't wake anyone.
    const PROCESS_TIME: c_int = 2;
    const THREAD_TIME: c_int = 3;
    if clock < 0 || clock == PROCESS_TIME || clock == THREAD_TIME {
        return EINVAL;
    }
    // SAFETY: the caller guarantees it.
    unsafe { attributes.write(clock) };
    0
}

/// # Safety
/// Both must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_condattr_getclock(attributes: *const c_int, clock: *mut c_int) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { clock.write(attributes.read()) };
    0
}

/// # Safety
/// `condition` must be valid for a write of 48 bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_cond_init(condition: *mut [u64; 6], _how: *const c_int) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { condition.write([0; 6]) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_cond_destroy(_condition: *mut c_void) -> i32 {
    0
}

fn signal(condition: &AtomicU32, most: u32) -> i32 {
    condition.fetch_add(1, Ordering::Release);
    wake(condition.as_ptr(), most);
    0
}

/// # Safety
/// `condition` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_cond_signal(condition: *const AtomicU32) -> i32 {
    // SAFETY: the caller guarantees it.
    signal(unsafe { &*condition }, 1)
}

/// # Safety
/// `condition` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_cond_broadcast(condition: *const AtomicU32) -> i32 {
    // SAFETY: the caller guarantees it.
    signal(unsafe { &*condition }, u32::MAX)
}

/// # Safety
/// Both must be valid, and the thread must have the mutex.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_cond_wait(condition: *const AtomicU32, mutex: *const Mutex) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe { pthread_cond_timedwait(condition, mutex, null()) }
}

/// # Safety
/// As for [`pthread_cond_wait`], and `end` must be null or valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_cond_timedwait(
    condition: *const AtomicU32,
    mutex: *const Mutex,
    end: *const Time,
) -> i32 {
    // SAFETY: the caller guarantees it.
    let (condition, mutex, end) = unsafe { (&*condition, &*mutex, end_at(end)) };
    let end = match end {
        Ok(end) => end,
        Err(error) => return error,
    };
    let count = condition.load(Ordering::Acquire);
    match mutex.unlock() {
        0 => {}
        error => return error,
    }
    // SAFETY: it's a reference.
    let result = unsafe { wait_for_word(condition.as_ptr(), count, end) };
    mutex.lock(None, true);
    if result == ETIMEDOUT { ETIMEDOUT } else { 0 }
}

// Locks for many readers or one writer. `pthread_rwlock_t` has 56 bytes, and the word
// counts the readers, or is -1 for a writer.

/// # Safety
/// `lock` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_rwlock_init(lock: *mut [u64; 7], _how: *const c_int) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { lock.write([0; 7]) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn pthread_rwlock_destroy(_lock: *mut c_void) -> i32 {
    0
}

fn take_shared(word: &AtomicI32, writes: bool, waits: bool, end: Option<u64>) -> i32 {
    loop {
        let old = word.load(Ordering::Relaxed);
        let new = match (writes, old) {
            (true, 0) => -1,
            (false, 0..) => old + 1,
            _ if !waits => return EBUSY,
            _ => {
                // SAFETY: it's a reference.
                match unsafe { wait_for_word(word.as_ptr().cast(), old as u32, end) } {
                    ETIMEDOUT => return ETIMEDOUT,
                    _ => continue,
                }
            }
        };
        let result = word.compare_exchange(old, new, Ordering::Acquire, Ordering::Relaxed);
        if result.is_ok() {
            return 0;
        }
    }
}

macro_rules! lock_functions {
    ($($name:ident($writes:literal, $waits:literal);)*) => { $(
        /// # Safety
        /// `lock` must be one.
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name(lock: *const AtomicI32) -> i32 {
            // SAFETY: the caller guarantees it.
            take_shared(unsafe { &*lock }, $writes, $waits, None)
        }
    )* };
}

lock_functions! {
    pthread_rwlock_rdlock(false, true);
    pthread_rwlock_tryrdlock(false, false);
    pthread_rwlock_wrlock(true, true);
    pthread_rwlock_trywrlock(true, false);
}

macro_rules! timed_lock_functions {
    ($($name:ident($writes:literal);)*) => { $(
        /// # Safety
        /// `lock` must be one, and `end` valid.
        #[unsafe(no_mangle)]
        unsafe extern "C" fn $name(lock: *const AtomicI32, end: *const Time) -> i32 {
            // SAFETY: the caller guarantees it.
            match unsafe { end_at(end) } {
                // SAFETY: as above.
                Ok(end) => take_shared(unsafe { &*lock }, $writes, true, end),
                Err(error) => error,
            }
        }
    )* };
}

timed_lock_functions! {
    pthread_rwlock_timedrdlock(false);
    pthread_rwlock_timedwrlock(true);
}

/// # Safety
/// `lock` must be one that the thread has.
#[unsafe(no_mangle)]
unsafe extern "C" fn pthread_rwlock_unlock(lock: *const AtomicI32) -> i32 {
    // SAFETY: the caller guarantees it.
    let word = unsafe { &*lock };
    if word.load(Ordering::Relaxed) < 0 {
        word.store(0, Ordering::Release);
    } else {
        word.fetch_sub(1, Ordering::Release);
    }
    wake(word.as_ptr().cast(), u32::MAX);
    0
}

// Semaphores. `sem_t` has 32 bytes, and starts with the count.

/// # Safety
/// `semaphore` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn sem_init(semaphore: *mut [u32; 8], _shared: i32, count: u32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { semaphore.write([count, 0, 0, 0, 0, 0, 0, 0]) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn sem_destroy(_semaphore: *mut c_void) -> i32 {
    0
}

/// # Safety
/// `semaphore` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn sem_post(semaphore: *const AtomicU32) -> i32 {
    // SAFETY: the caller guarantees it.
    signal(unsafe { &*semaphore }, 1)
}

/// Takes one if there is any.
fn take_one(count: &AtomicU32) -> bool {
    let less = |count: u32| count.checked_sub(1);
    count
        .try_update(Ordering::Acquire, Ordering::Relaxed, less)
        .is_ok()
}

/// # Safety
/// `semaphore` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn sem_trywait(semaphore: *const AtomicU32) -> i32 {
    // SAFETY: the caller guarantees it.
    match take_one(unsafe { &*semaphore }) {
        true => 0,
        false => set_errno(EAGAIN),
    }
}

/// # Safety
/// `semaphore` must be one.
#[unsafe(no_mangle)]
unsafe extern "C" fn sem_wait(semaphore: *const AtomicU32) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe { sem_timedwait(semaphore, null()) }
}

/// # Safety
/// `semaphore` must be one, and `end` null or valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn sem_timedwait(semaphore: *const AtomicU32, end: *const Time) -> i32 {
    // SAFETY: the caller guarantees it.
    let (count, end) = unsafe { (&*semaphore, end_at(end)) };
    let end = match end {
        Ok(end) => end,
        Err(error) => return set_errno(error),
    };
    while !take_one(count) {
        // SAFETY: it's a reference.
        if unsafe { wait_for_word(count.as_ptr(), 0, end) } == ETIMEDOUT {
            return set_errno(ETIMEDOUT);
        }
    }
    0
}

/// # Safety
/// `semaphore` must be one, and `count` valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn sem_getvalue(semaphore: *const AtomicU32, count: *mut u32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { count.write((*semaphore).load(Ordering::Relaxed)) };
    0
}
