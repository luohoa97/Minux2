//! The page where init says which services there are. A program that got it can
//! only read it, and learns nothing but this.

use crate::{Endpoint, Message, picker::words};
use abi::Error;
use core::sync::atomic::{AtomicU32, Ordering};

/// Where init and the shell map it. The page tables for the start page are enough.
pub const ADDRESS: u64 = abi::START_PAGE + abi::FRAME_SIZE;

pub const NAME: usize = 24;
pub const MAX: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    /// Until the services that it uses are ready.
    Waiting = 1,
    Starting,
    Ready,
    /// It finished, or crashed too often.
    Stopped,
}

/// Never changes, apart from the numbers.
#[repr(C)]
pub struct Entry {
    name: [u8; NAME],
    /// Zero for entries that aren't used.
    state: AtomicU32,
    restarts: AtomicU32,
}

#[repr(C)]
pub struct List([Entry; MAX]);

const _: () = assert!(size_of::<List>() <= abi::FRAME_SIZE as usize);

impl List {
    /// Finds the list in memory.
    ///
    /// # Safety
    /// The frame that init handed out must be mapped there, and stay.
    pub unsafe fn at(address: u64) -> &'static Self {
        // SAFETY: the caller guarantees it, and the numbers are atomic.
        unsafe { &*(address as *const Self) }
    }

    /// Writes the names into a new page, where every service waits.
    ///
    /// # Safety
    /// A page that only this program can write to must be mapped there, and stay.
    /// Nobody else may use it yet.
    pub unsafe fn create<'a>(address: u64, names: impl Iterator<Item = &'a str>) -> &'static Self {
        let entries = address as *mut Entry;
        for (i, name) in names.take(MAX).enumerate() {
            // SAFETY: it's inside the page, as checked above.
            unsafe {
                entries.add(i).write(Entry {
                    name: short(name),
                    state: AtomicU32::new(State::Waiting as u32),
                    restarts: AtomicU32::new(0),
                });
            }
        }
        // SAFETY: the caller guarantees it.
        unsafe { Self::at(address) }
    }

    pub fn update(&self, i: usize, state: State, restarts: u32) {
        self.0[i].restarts.store(restarts, Ordering::Relaxed);
        self.0[i].state.store(state as u32, Ordering::Release);
    }

    /// The names of those whose bits are set.
    pub fn names(&self, set: u64) -> impl Iterator<Item = &str> {
        let all = self.iter().enumerate();
        all.filter_map(move |(i, (name, ..))| (set & 1 << i != 0).then_some(name))
    }

    /// The name of every service, its state and how often it was restarted.
    pub fn iter(&self) -> impl Iterator<Item = (&str, State, u32)> {
        self.0.iter().filter_map(|entry| {
            let state = match entry.state.load(Ordering::Acquire) {
                1 => State::Waiting,
                2 => State::Starting,
                3 => State::Ready,
                4 => State::Stopped,
                _ => return None,
            };
            let name = entry.name.split(|byte| *byte == 0).next()?;
            let restarts = entry.restarts.load(Ordering::Relaxed);
            Some((str::from_utf8(name).ok()?, state, restarts))
        })
    }
}

/// Where a program maps the names that it got as [`PROGRAMS`](crate::shell::PROGRAMS).
pub const PROGRAMS_ADDRESS: u64 = ADDRESS + abi::FRAME_SIZE;

/// The names of the programs that a shell started, as they were when it wrote them down.
/// In memory it's a page of lines that ends with a zero. The first is the shell itself.
pub struct Programs(&'static str);

impl Programs {
    /// Finds the names in memory.
    ///
    /// # Safety
    /// The page must be mapped there, and stay the same.
    pub unsafe fn at(address: u64) -> Self {
        // SAFETY: the caller guarantees it.
        let page = unsafe { &*(address as *const [u8; abi::FRAME_SIZE as usize]) };
        let text = page.split(|byte| *byte == 0).next().unwrap_or_default();
        Self(str::from_utf8(text).unwrap_or_default())
    }

    pub fn shell(&self) -> &str {
        self.0.lines().next().unwrap_or_default()
    }

    pub fn started(&self) -> impl Iterator<Item = &str> {
        self.0.lines().skip(1)
    }
}

/// Labels of the calls to init. Each needs its own capability, so a program that may
/// restart services can't turn the computer off.
pub const RESTART: u64 = 1;
pub const POWER_OFF: u64 = 2;
pub const REBOOT: u64 = 3;
/// These two need the same capability, but not the one for [`RESTART`].
pub const STOP: u64 = 4;
pub const START: u64 = 5;
/// Only asks whether [`POWER_OFF`] can work. The answer is [`Answer::Done`] if it can.
pub const CAN_POWER_OFF: u64 = 6;

/// What init answers. It does what it was asked for only after that, because the one
/// who asked could end with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Answer {
    Done = 0,
    /// The capability isn't for that.
    NotAllowed,
    /// There is no such service.
    Unknown,
    /// It doesn't run, so it can't restart or stop.
    NotRunning,
    /// Open files are only safe while it runs.
    Needed,
    /// The computer doesn't say how that works.
    Impossible,
    /// All programs have their memory from it, so all of them would end.
    InUse,
    /// It already runs, so it can't start.
    Running,
    /// It isn't stopped, and starts once it can.
    Waiting,
    /// It ended too often, or its device didn't stop. Nothing brings that back.
    GivenUp,
    /// Nobody could start it again, because every shell would end with it.
    LastShell,
}

/// The name as init compares it.
pub fn short(name: &str) -> [u8; NAME] {
    let mut short = [0; NAME];
    let length = name.len().min(NAME);
    short[..length].copy_from_slice(&name.as_bytes()[..length]);
    short
}

fn ask(init: Endpoint, message: Message) -> Result<Answer, Error> {
    ask_more(init, message).map(|(answer, _)| answer)
}

/// Also returns the services that the answer is about, see [`List::names`].
fn ask_more(init: Endpoint, message: Message) -> Result<(Answer, u64), Error> {
    let reply = init.call(message)?;
    let answer = match reply.label {
        0 => Answer::Done,
        1 => Answer::NotAllowed,
        2 => Answer::Unknown,
        3 => Answer::NotRunning,
        4 => Answer::Needed,
        6 => Answer::InUse,
        7 => Answer::Running,
        8 => Answer::Waiting,
        9 => Answer::GivenUp,
        10 => Answer::LastShell,
        _ => Answer::Impossible,
    };
    Ok((answer, reply.words[0]))
}

/// Asks init to restart a service, with the capability called
/// [`RESTART`](crate::shell::RESTART).
pub fn restart(init: Endpoint, name: &str) -> Result<Answer, Error> {
    if name.len() > NAME {
        return Ok(Answer::Unknown);
    }
    ask(
        init,
        Message {
            label: RESTART,
            words: words(&short(name)),
        },
    )
}

/// Asks init to stop a service until someone starts it, with the capability called
/// [`STOP`](crate::shell::STOP). Also returns which others end with it.
pub fn stop(init: Endpoint, name: &str) -> Result<(Answer, u64), Error> {
    ask_about(init, STOP, name)
}

/// Asks init to start a service that is stopped, with the same capability. Also returns
/// which stopped ones it has to wait for.
pub fn start(init: Endpoint, name: &str) -> Result<(Answer, u64), Error> {
    ask_about(init, START, name)
}

fn ask_about(init: Endpoint, label: u64, name: &str) -> Result<(Answer, u64), Error> {
    if name.len() > NAME {
        return Ok((Answer::Unknown, 0));
    }
    let words = words(&short(name));
    ask_more(init, Message { label, words })
}

/// Asks init for [`POWER_OFF`], [`REBOOT`] or [`CAN_POWER_OFF`], with the capability called
/// [`POWER`](crate::shell::POWER).
pub fn power(init: Endpoint, label: u64) -> Result<Answer, Error> {
    ask(
        init,
        Message {
            label,
            ..Message::default()
        },
    )
}
