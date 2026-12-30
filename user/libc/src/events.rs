//! Waiting for many things at once: `epoll` and `poll`, and two things to wait for,
//! `eventfd` and `timerfd`.
//!
//! Programs with one thread have nothing that changes while they do something else.
//! Waiting means to look at everything, and then to wait for calls from others, up to
//! the first timer.

use crate::{
    compositor, connections,
    descriptors::{Open, What, add_new, fail, get},
    files::Failure,
    lock::{self, hold},
    pipes::LOOK_EVERY,
    posix::{EINVAL, Time, has_date, set_errno},
    processes, terminal,
    threads::{self, OUTSIDE, bit_for, changed_for},
};
use alloc::{
    rc::{Rc, Weak},
    vec::Vec,
};
use core::{
    cell::{Cell, RefCell},
    slice,
};
use rt::{clock, date_at_boot};

/// Something can be read. These are the same for `poll` and `epoll`.
pub const IN: u32 = 1;
pub const OUT: u32 = 4;
pub const ERROR: u32 = 8;
/// The other end is gone.
pub const HANG_UP: u32 = 0x10;
/// Those two count even if nobody asked.
const ALWAYS: u32 = ERROR | HANG_UP;

/// What could be done now without waiting.
pub fn ready(open: &Open) -> u32 {
    match &open.what {
        What::Counter(counter) => counter.ready(),
        What::Timer(timer) => {
            if timer.is_due() {
                IN
            } else {
                0
            }
        }
        What::Poller(poller) => {
            if poller.any_ready() {
                IN
            } else {
                0
            }
        }
        What::Socket(socket) => socket.ready(),
        What::Program(program) => program.ready(),
        What::Stream(stream) => stream.ready(),
        What::Client(client) => client.ready(),
        What::Master(master) => master.ready(),
        What::Listener => {
            if connections::is_anyone_new() {
                IN
            } else {
                0
            }
        }
        What::Signals | What::Card(_) | What::Shell(_) => 0,
        // Whoever uses it gives commands to the card, which does them in order.
        What::Picture(_) => IN | OUT,
        What::Process(process) => {
            if processes::has_ended(*process) {
                IN
            } else {
                0
            }
        }
        What::Pipe(end) => end.ready(),
        What::Terminal => {
            if open.can_read && terminal::has_input() {
                IN | OUT
            } else {
                OUT
            }
        }
        _ => IN | OUT,
    }
}

/// When this will be ready if nothing else happens.
fn next(open: &Open) -> Option<u64> {
    match &open.what {
        What::Timer(timer) => timer.next.get(),
        What::Pipe(end) if !end.wakes() => Some(clock() + LOOK_EVERY),
        What::Poller(poller) => {
            let watched = poller.watched.borrow();
            let open = watched.iter().filter_map(|w| w.open.upgrade());
            open.filter_map(|open| next(&open)).min()
        }
        _ => None,
    }
}

/// Which [`changed_for`] is about this.
pub fn bits(open: &Open) -> u64 {
    match &open.what {
        What::Counter(_) | What::Timer(_) => bit_for(open),
        What::Poller(poller) => {
            let watched = poller.watched.borrow();
            let open_ones = watched.iter().filter_map(|w| w.open.upgrade());
            open_ones.fold(bit_for(open), |all, open| all | bits(&open))
        }
        What::File(_)
        | What::Served(_)
        | What::Directory
        | What::Memory(_)
        | What::Null
        | What::Random => 0,
        _ => OUTSIDE,
    }
}

/// Runs `look` until it finds something, or it's too late. `next` says when to look
/// again.
pub fn wait<R>(
    end: Option<u64>,
    look: impl FnMut() -> Option<R>,
    next: impl Fn() -> Option<u64>,
) -> Option<R> {
    wait_for(|| OUTSIDE, end, look, next)
}

/// The same for things with these [`bits`].
fn wait_for<R>(
    bits: impl Fn() -> u64,
    end: Option<u64>,
    mut look: impl FnMut() -> Option<R>,
    next: impl Fn() -> Option<u64>,
) -> Option<R> {
    loop {
        if let Some(found) = look() {
            return Some(found);
        }
        let now = clock();
        if end.is_some_and(|end| end <= now) {
            return None;
        }
        let until = [end, next()].into_iter().flatten().min();
        let limit = until.map(|until| until.saturating_sub(now));
        if lock::is_on() {
            // Whoever only waits for other threads leaves the windows to those that don't.
            let bits = bits();
            let limit = match bits & OUTSIDE {
                0 => limit,
                _ => compositor::tidy(limit),
            };
            threads::wait_for_change(bits, limit);
        } else {
            connections::wait_for_others(limit);
        }
    }
}

/// Waits until something has one of these events, or fails if it isn't supposed to
/// wait.
pub fn wait_until_ready(open: &Open, events: u32) -> Result<(), Failure> {
    let look = || (ready(open) & (events | ALWAYS) != 0).then_some(());
    let end = open.is_impatient.get().then_some(0);
    wait_for(|| bits(open), end, look, || next(open)).ok_or(Failure::TryAgain)
}

/// From a timeout as C has it, where -1 is forever.
fn end(timeout: i32) -> Option<u64> {
    let timeout = u64::try_from(timeout).ok()?;
    Some(if timeout == 0 { 0 } else { clock() + timeout })
}

/// An `eventfd`.
pub struct Counter {
    count: Cell<u64>,
    /// Whether it counts down one by one.
    is_semaphore: bool,
}

impl Counter {
    fn ready(&self) -> u32 {
        let count = self.count.get();
        (if count > 0 { IN } else { 0 }) | (if count < u64::MAX - 1 { OUT } else { 0 })
    }

    pub fn read(&self, open: &Open, to: &mut [u8]) -> Result<usize, Failure> {
        let to = to.first_chunk_mut().ok_or(Failure::BadArgument)?;
        wait_until_ready(open, IN)?;
        let count = if self.is_semaphore {
            1
        } else {
            self.count.get()
        };
        let was_full = self.ready() & OUT == 0;
        self.count.set(self.count.get() - count);
        if was_full {
            changed_for(bit_for(open));
        }
        *to = count.to_le_bytes();
        Ok(8)
    }

    pub fn write(&self, open: &Open, from: &[u8]) -> Result<usize, Failure> {
        let more = u64::from_le_bytes(*from.first_chunk().ok_or(Failure::BadArgument)?);
        let count = self.count.get().checked_add(more);
        match count.filter(|count| *count < u64::MAX) {
            Some(count) => {
                let was_ready = self.ready() & IN != 0;
                self.count.set(count);
                // Otherwise, everyone knows already.
                if !was_ready {
                    changed_for(bit_for(open));
                }
            }
            None if more == u64::MAX => return Err(Failure::BadArgument),
            // Only this thread could make room.
            None => return Err(Failure::TryAgain),
        }
        Ok(8)
    }
}

#[unsafe(no_mangle)]
extern "C" fn eventfd(count: u32, flags: i32) -> i32 {
    let _lock = hold();
    const EFD_SEMAPHORE: i32 = 1;
    let counter = Counter {
        count: Cell::new(count.into()),
        is_semaphore: flags & EFD_SEMAPHORE != 0,
    };
    add_new(What::Counter(counter), flags)
}

/// A `timerfd`. All times are in milliseconds, because the kernel's are.
pub struct Timer {
    next: Cell<Option<u64>>,
    /// Zero if it's due only once.
    interval: Cell<u64>,
    /// Whether exact times are dates, instead of since boot.
    has_date: bool,
}

impl Timer {
    fn is_due(&self) -> bool {
        self.next.get().is_some_and(|next| next <= clock())
    }

    /// Returns how often it was due since the last time.
    pub fn read(&self, open: &Open, to: &mut [u8]) -> Result<usize, Failure> {
        let to = to.first_chunk_mut().ok_or(Failure::BadArgument)?;
        wait_until_ready(open, IN)?;
        let next = self.next.get().unwrap_or(0);
        let interval = self.interval.get();
        let more = (clock() - next).checked_div(interval).unwrap_or(0);
        let next = next + (more + 1) * interval;
        self.next.set((interval > 0).then_some(next));
        *to = (more + 1).to_le_bytes();
        Ok(8)
    }
}

/// `struct itimerspec`.
#[repr(C)]
struct TimerTimes {
    interval: Time,
    next: Time,
}

#[unsafe(no_mangle)]
extern "C" fn timerfd_create(clock: i32, flags: i32) -> i32 {
    let _lock = hold();
    let timer = Timer {
        next: Cell::new(None),
        interval: Cell::new(0),
        has_date: has_date(clock),
    };
    add_new(What::Timer(timer), flags)
}

/// # Safety
/// `new` must be valid for a read, and `old` null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn timerfd_settime(
    number: i32,
    flags: i32,
    new: *const TimerTimes,
    old: *mut TimerTimes,
) -> i32 {
    let _lock = hold();
    const TFD_TIMER_ABSTIME: i32 = 1;
    let open = match get(number) {
        Ok(open) => open,
        Err(why) => return fail(why),
    };
    let What::Timer(timer) = &open.what else {
        return set_errno(EINVAL);
    };
    if !old.is_null() {
        let left = timer
            .next
            .get()
            .map_or(0, |next| next.saturating_sub(clock()).max(1));
        let times = TimerTimes {
            interval: Time::from_milliseconds(timer.interval.get()),
            next: Time::from_milliseconds(left),
        };
        // SAFETY: the caller guarantees it.
        unsafe { old.write(times) };
    }
    // SAFETY: the caller guarantees it.
    let new = unsafe { &*new };
    let (Some(interval), Some(next)) = (new.interval.milliseconds(), new.next.milliseconds())
    else {
        return set_errno(EINVAL);
    };
    let due = if flags & TFD_TIMER_ABSTIME == 0 {
        clock().saturating_add(next)
    } else if timer.has_date {
        next.saturating_sub(date_at_boot() * 1000)
    } else {
        next
    };
    timer.next.set((next > 0).then_some(due));
    timer.interval.set(interval);
    changed_for(bits(&open));
    0
}

/// An `epoll` instance.
pub struct Poller {
    watched: RefCell<Vec<Watched>>,
}

struct Watched {
    number: i32,
    /// It's gone from here as soon as it's closed.
    open: Weak<Open>,
    event: Event,
}

/// `struct epoll_event`. On x86-64, C packs it.
#[derive(Clone, Copy)]
#[repr(C, packed)]
struct Event {
    events: u32,
    data: u64,
}

const EPOLL_ONE_SHOT: u32 = 1 << 30;

impl Watched {
    /// Which of the events it waits for happened.
    fn ready(&self) -> u32 {
        let events = self.event.events;
        // Turned off after a single one.
        if events & !EPOLL_ONE_SHOT == 0 {
            return 0;
        }
        self.open.upgrade().map_or(0, |open| ready(&open)) & (events | ALWAYS)
    }
}

impl Poller {
    fn any_ready(&self) -> bool {
        self.watched.borrow().iter().any(|w| w.ready() != 0)
    }

    /// Fills in as many events as fit, and returns how many.
    fn look(&self, events: &mut [Event]) -> usize {
        let mut watched = self.watched.borrow_mut();
        watched.retain(|w| w.open.strong_count() > 0);
        let mut count = 0;
        for i in 0..watched.len() {
            let ready = watched[i].ready();
            if ready == 0 {
                continue;
            }
            let Some(event) = events.get_mut(count) else {
                // The others are first next time.
                watched.rotate_left(i);
                break;
            };
            *event = Event {
                events: ready,
                data: watched[i].event.data,
            };
            count += 1;
            if watched[i].event.events & EPOLL_ONE_SHOT != 0 {
                watched[i].event.events = EPOLL_ONE_SHOT;
            }
        }
        count
    }
}

#[unsafe(no_mangle)]
extern "C" fn epoll_create1(_flags: i32) -> i32 {
    let _lock = hold();
    let poller = Poller {
        watched: RefCell::new(Vec::new()),
    };
    add_new(What::Poller(poller), 0)
}

#[unsafe(no_mangle)]
extern "C" fn epoll_create(_size: i32) -> i32 {
    let _lock = hold();
    epoll_create1(0)
}

/// # Safety
/// `event` must be valid for a read, unless this removes something.
#[unsafe(no_mangle)]
unsafe extern "C" fn epoll_ctl(
    poller: i32,
    operation: i32,
    number: i32,
    event: *const Event,
) -> i32 {
    let _lock = hold();
    const ADD: i32 = 1;
    const REMOVE: i32 = 2;
    const CHANGE: i32 = 3;
    const EPERM: i32 = 1;

    let (poller, open) = match (get(poller), get(number)) {
        (Ok(poller), Ok(open)) => (poller, open),
        _ => return fail(Failure::NotOpen),
    };
    let What::Poller(this) = &poller.what else {
        return set_errno(EINVAL);
    };
    if Rc::ptr_eq(&poller, &open) {
        return set_errno(EINVAL);
    }
    if matches!(
        open.what,
        What::File(_)
            | What::Served(_)
            | What::Directory
            | What::Memory(_)
            | What::Null
            | What::Random
    ) {
        // Those never have to wait.
        return set_errno(EPERM);
    }
    let mut watched = this.watched.borrow_mut();
    let is_it = |w: &Watched| w.number == number && w.open.ptr_eq(&Rc::downgrade(&open));
    let place = watched.iter().position(is_it);
    match (operation, place) {
        (ADD, Some(_)) => return fail(Failure::Exists),
        (REMOVE | CHANGE, None) => return fail(Failure::NotFound),
        (REMOVE, Some(place)) => {
            watched.remove(place);
        }
        (ADD, None) => watched.push(Watched {
            number,
            open: Rc::downgrade(&open),
            // SAFETY: the caller guarantees it.
            event: unsafe { event.read() },
        }),
        // SAFETY: as above.
        (CHANGE, Some(place)) => watched[place].event = unsafe { event.read() },
        _ => return set_errno(EINVAL),
    }
    drop(watched);
    changed_for(bit_for(&raw const *poller));
    0
}

/// # Safety
/// `events` must have room for `room` of them.
#[unsafe(no_mangle)]
unsafe extern "C" fn epoll_wait(poller: i32, events: *mut Event, room: i32, timeout: i32) -> i32 {
    let _lock = hold();
    let open = match get(poller) {
        Ok(open) => open,
        Err(why) => return fail(why),
    };
    let (What::Poller(this), 1..) = (&open.what, room) else {
        return set_errno(EINVAL);
    };
    // SAFETY: the caller guarantees it.
    let events = unsafe { slice::from_raw_parts_mut(events, room as usize) };
    connections::look_at_others();
    let look = || Some(this.look(events)).filter(|count| *count > 0);
    wait_for(|| bits(&open), end(timeout), look, || next(&open)).unwrap_or(0) as i32
}

/// `struct pollfd`.
#[repr(C)]
struct Polled {
    number: i32,
    events: i16,
    found: i16,
}

/// # Safety
/// There must be `count` of them.
#[unsafe(no_mangle)]
unsafe extern "C" fn poll(polled: *mut Polled, count: u64, timeout: i32) -> i32 {
    let _lock = hold();
    const NOT_OPEN: i16 = 0x20;
    let polled = match count {
        0 => &mut [],
        // SAFETY: the caller guarantees it.
        _ => unsafe { slice::from_raw_parts_mut(polled, count as usize) },
    };
    let open: Vec<_> = polled.iter().map(|p| get(p.number)).collect();
    connections::look_at_others();
    let look = || {
        for (polled, open) in polled.iter_mut().zip(&open) {
            polled.found = match open {
                Ok(open) => ready(open) as i16 & (polled.events | ALWAYS as i16),
                Err(_) if polled.number < 0 => 0,
                Err(_) => NOT_OPEN,
            };
        }
        let count = polled.iter().filter(|p| p.found != 0).count();
        (count > 0).then_some(count)
    };
    let next = || open.iter().flatten().filter_map(|open| next(open)).min();
    let bits = || open.iter().flatten().fold(0, |all, open| all | bits(open));
    wait_for(bits, end(timeout), look, next).unwrap_or(0) as i32
}

/// There are no signals that a mask could hold back.
///
/// # Safety
/// As for [`poll`], and `timeout` must be null or valid for a read.
#[unsafe(no_mangle)]
unsafe extern "C" fn ppoll(
    polled: *mut Polled,
    count: u64,
    timeout: *const Time,
    _mask: *const u64,
) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let timeout = match unsafe { timeout.as_ref() } {
        None => -1,
        Some(time) => match time.milliseconds() {
            Some(time) => i32::try_from(time).unwrap_or(i32::MAX),
            None => return set_errno(EINVAL),
        },
    };
    // SAFETY: as above.
    unsafe { poll(polled, count, timeout) }
}

/// `select`, with sets of numbers as bits.
///
/// # Safety
/// The sets must be null or valid for `count` bits, rounded up to 64.
pub unsafe fn select(count: i32, sets: [*mut u64; 3], limit: Option<u64>) -> i32 {
    const WANTED: [u32; 3] = [IN | HANG_UP | ERROR, OUT | ERROR, 0];
    let mut all = Vec::new();
    for number in 0..count.max(0) {
        let (word, bit) = (number as usize / 64, 1_u64 << (number % 64));
        for (kind, set) in sets.iter().enumerate().filter(|(_, set)| !set.is_null()) {
            // SAFETY: the caller guarantees it.
            if unsafe { set.add(word).read() } & bit != 0 {
                match get(number) {
                    Ok(open) => all.push((kind, word, bit, open)),
                    Err(why) => return fail(why),
                }
            }
        }
    }
    connections::look_at_others();
    let is_ready = |kind: usize, open: &Open| ready(open) & WANTED[kind] != 0;
    let look = || {
        let any = all.iter().any(|(kind, _, _, open)| is_ready(*kind, open));
        any.then_some(())
    };
    let next = || all.iter().filter_map(|(_, _, _, open)| next(open)).min();
    let end = limit.map(|limit| {
        if limit == 0 {
            0
        } else {
            clock().saturating_add(limit)
        }
    });
    let bits = || all.iter().fold(0, |sum, (_, _, _, open)| sum | bits(open));
    wait_for(bits, end, look, next);
    let mut found = 0;
    for (kind, word, bit, open) in &all {
        if is_ready(*kind, open) {
            found += 1;
        } else {
            // SAFETY: as above.
            unsafe { *sets[*kind].add(*word) &= !bit };
        }
    }
    found
}
