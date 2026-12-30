//! For programs that are the terminal of others.
//!
//! A program can make terminals for what it starts itself, with `openpty`. Whatever it then
//! starts with `posix_spawn` and the other side as file 0 has that terminal, and is its
//! shell. Nothing forks. The program can only start what its needs allow, so a terminal
//! alone gives nobody anything.
//!
//! Or init or the launcher starts the shell, and hands out the endpoint for it as "console".
//! That one is for `forkpty`, which needs a program without threads.
//!
//! All terminals of a program share an endpoint, and the badge says which one a caller has.
//! What goes over it is in [`rt::terminal`]. In a program with threads, the first one takes
//! the calls, see [`crate::threads`].

use crate::{
    Local,
    descriptors::{Open, What, add_new, close, fail},
    events::{HANG_UP, IN, OUT, wait_until_ready},
    files::Failure,
    heap, lock, news,
    posix::{EINVAL, set_errno},
    terminal::Modes,
    threads,
};
use abi::{Error, FRAME_SIZE, kind, rights};
use alloc::vec::Vec;
use core::{
    ffi::{CStr, c_char, c_void},
    num::NonZeroU32,
};
use rt::{
    Event, Extra, Notification, Received, clock,
    object::{copy, make},
    service::Calls,
    terminal::{Answer, Input, message, reply_and_forget},
    text::{self, OK, REFUSED},
};

/// How much text can wait for the terminal. A program that writes more has to wait, and so do
/// those in the other terminals of the same program.
const ENOUGH: usize = 4096;
/// The same for a program with several terminals.
const ENOUGH_FOR_MANY: usize = 64 << 10;
/// How often to look for calls while the program has other work, in milliseconds.
const LOOK_EVERY: u64 = 10;
/// No program has more open files.
const MOST: usize = 128;

const TIOCGWINSZ: u64 = 0x5413;
const TIOCSWINSZ: u64 = 0x5414;
const FIONREAD: u64 = 0x541b;

/// The one whose shell somebody else started.
const GIVEN: u32 = 0;

/// What this program needs to be a terminal.
#[derive(Clone, Copy)]
struct Grant {
    calls: Calls,
    /// The same endpoint, with the send and the grant right.
    own: u64,
}

/// `struct winsize`.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Size {
    rows: u16,
    columns: u16,
    pixels: [u16; 2],
}

struct Pty {
    /// The lower half of its callers' badges.
    number: u32,
    input: Input,
    /// What programs wrote and the terminal has not read.
    output: Vec<u8>,
    /// Until there is one, programs that call have to wait.
    size: Option<Size>,
    /// Nothing here uses them. The programs have their own.
    modes: Modes,
    /// What this program started in there.
    shell: Option<i32>,
    /// The shell is done.
    is_over: bool,
}

struct All {
    /// For `forkpty`.
    given: Option<Grant>,
    /// For the others, once there was one.
    own: Option<Grant>,
    ptys: Vec<Pty>,
    last: u32,
    last_look: u64,
    /// For text that comes in memory.
    page: Page,
}

type Page = [u8; FRAME_SIZE as usize];

static ALL: Local<All> = Local::new(All {
    given: None,
    own: None,
    ptys: Vec::new(),
    last: GIVEN,
    last_look: 0,
    page: [0; FRAME_SIZE as usize],
});

/// Lets C code be the terminal of the programs that call this endpoint. `own` is a
/// handle to it with the send and the grant right.
pub fn use_console(calls: Calls, own: u64) {
    ALL.with(|all| all.given = Some(Grant { calls, own }));
}

/// The open file for the terminal's side, by its number.
pub struct Master(u32);

impl Drop for Master {
    fn drop(&mut self) {
        with(self.0, |pty| pty.input.forget_all());
        ALL.with(|all| all.ptys.retain(|pty| pty.number != self.0));
        // The others may not have to wait for this one any more.
        threads::wake_first();
    }
}

impl Master {
    pub fn ready(&self) -> u32 {
        with(self.0, |pty| {
            let typed = if pty.has_room() { OUT } else { 0 };
            match (pty.output.is_empty(), pty.is_over) {
                (false, _) => IN | typed,
                (true, false) => typed,
                (true, true) => HANG_UP,
            }
        })
        .unwrap_or(HANG_UP)
    }

    pub fn read(&self, open: &Open, to: &mut [u8]) -> Result<usize, Failure> {
        loop {
            let count = with(self.0, |pty| {
                let was_full = pty.is_full();
                let count = pty.output.len().min(to.len());
                to[..count].copy_from_slice(&pty.output[..count]);
                pty.output.drain(..count);
                if was_full && !pty.is_full() {
                    threads::wake_first();
                }
                (count > 0 || pty.is_over).then_some(count)
            });
            match count.unwrap_or(Some(0)) {
                Some(count) => return Ok(count),
                None if open.is_impatient.get() => return Err(Failure::TryAgain),
                None => wait_until_ready(open, IN)?,
            }
        }
    }

    pub fn write(&self, open: &Open, typed: &[u8]) -> Result<usize, Failure> {
        // If nobody reads what someone types, it gets lost at some point, as on Linux.
        if self.0 == GIVEN {
            with(self.0, |pty| pty.input.push(typed));
            return Ok(typed.len());
        }
        wait_until_ready(open, OUT)?;
        with(self.0, |pty| {
            let count = typed.len().min(pty.input.room());
            pty.input.push(&typed[..count]);
            count
        })
        .ok_or(Failure::Broken)
    }

    /// # Safety
    /// `argument` must be valid for the request.
    pub unsafe fn control(&self, request: u64, argument: *mut c_void) -> i32 {
        // SAFETY: passed on to the caller.
        unsafe { control(self.0, request, argument) }
    }

    pub fn number(&self) -> u32 {
        self.0
    }
}

/// # Safety
/// `argument` must be valid for the request.
pub unsafe fn control(number: u32, request: u64, argument: *mut c_void) -> i32 {
    let result = with(number, |pty| {
        match (request, pty.size) {
            (TIOCSWINSZ, old) => {
                // SAFETY: the caller guarantees it.
                let new = unsafe { argument.cast::<Size>().read() };
                pty.size = Some(new);
                if old != Some(new) {
                    pty.input.resized();
                }
            }
            // SAFETY: as above.
            (TIOCGWINSZ, Some(size)) => unsafe { argument.cast::<Size>().write(size) },
            // SAFETY: as above.
            (FIONREAD, _) => unsafe { argument.cast::<i32>().write(pty.output.len() as i32) },
            _ => return Err(EINVAL),
        }
        Ok(())
    });
    match result {
        Some(Ok(())) => 0,
        Some(Err(error)) => set_errno(error),
        None => fail(Failure::Broken),
    }
}

fn with<R>(number: u32, f: impl FnOnce(&mut Pty) -> R) -> Option<R> {
    ALL.with(|all| {
        let mut ptys = all.ptys.iter_mut();
        ptys.find(|pty| pty.number == number).map(f)
    })
}

pub fn modes(number: u32) -> Option<Modes> {
    with(number, |pty| pty.modes)
}

pub fn set_modes(number: u32, modes: Modes) {
    with(number, |pty| pty.modes = modes);
}

/// The group of programs that reads what someone types. That's the number of the shell, or
/// one that isn't any program of this one.
pub fn foreground(number: u32) -> Option<i32> {
    /// Programs count from 1, and nobody starts this many.
    const OTHERS: i32 = 1 << 30;
    with(number, |pty| match (pty.input.reader(), pty.shell) {
        (None, Some(shell)) => shell,
        (None, None) => 0,
        (Some(group), _) => OTHERS | group as i32,
    })
}

/// A capability for a program that this one starts in one of its own terminals. It needs the
/// grant right to go there.
pub fn console(number: u32) -> Result<u64, Error> {
    let own = ALL.with(|all| {
        let is_there = all.ptys.iter().any(|pty| pty.number == number);
        all.own.filter(|_| is_there)
    });
    let own = own.ok_or(Error::BadArgument)?.own;
    copy(own, rights::SEND | rights::GRANT, number.into())
}

/// Call this when that program runs.
pub fn use_shell(number: u32, process: i32) {
    with(number, |pty| pty.shell = Some(process));
}

/// Whether a path is that of an open terminal.
pub fn find(path: &[u8]) -> Option<u32> {
    let number = path.strip_prefix(b"dev/pts/")?;
    let number: u32 = str::from_utf8(number).ok()?.parse().ok()?;
    with(number, |_| number).filter(|number| *number != GIVEN)
}

/// Whether other programs can call this one.
pub fn is_open() -> bool {
    ALL.with(|all| !all.ptys.is_empty())
}

/// Like [`news::wait`], but also takes what programs write.
pub fn wait(limit: u64) -> u64 {
    let limit = NonZeroU32::new(u32::try_from(limit).unwrap_or(u32::MAX));
    let (Some(calls), Ok(news), Some(limit)) = (calls(), news::notification(), limit) else {
        return news::wait(limit.map_or(0, |limit| limit.get().into()));
    };
    take_or_wait(calls, news, Some(limit))
}

/// The same for the first thread of a program with others, until something happens. It must not
/// hold the lock.
pub fn wait_beside_threads(news: Notification) -> u64 {
    match calls() {
        Some(calls) => take_or_wait(calls, news, None),
        None => news.wait().unwrap_or(0),
    }
}

fn take_or_wait(calls: Calls, news: Notification, limit: Option<NonZeroU32>) -> u64 {
    match calls.recv_or_wait(true, news, limit) {
        Ok(Event::Call(request)) => {
            answer(&request);
            take_calls();
        }
        Ok(Event::Bits(bits)) => return bits,
        Err(Error::TimedOut) => {}
        // It can't be, but then this must not spin.
        Err(_) => rt::sleep(1),
    }
    0
}

/// Takes what programs write, without waiting much.
pub fn look() {
    if ALL.with(|all| !all.ptys.is_empty() && clock() >= all.last_look + LOOK_EVERY) {
        take_calls();
    }
}

/// Where calls come from, if there can be any and none has to wait.
fn calls() -> Option<Calls> {
    ALL.with(|all| {
        let first = all.ptys.first()?;
        let grant = match first.number {
            GIVEN => all.given,
            _ => all.own,
        };
        let is_ready = |pty: &Pty| pty.size.is_some() && !pty.is_full();
        let is_done = first.number == GIVEN && first.is_over;
        let takes = !is_done && all.ptys.iter().all(is_ready);
        grant.filter(|_| takes).map(|grant| grant.calls)
    })
}

/// Answers calls as long as they come one right after the other, up to a limit, so that
/// a program that never stops can't keep this from everything else.
fn take_calls() {
    for _ in 0..64 {
        let Some(calls) = calls() else { break };
        let Ok(request) = calls.recv_for(true, NonZeroU32::MIN) else {
            break;
        };
        answer(&request);
    }
    ALL.with(|all| all.last_look = clock());
}

fn answer(request: &Received) {
    let answer = ALL.with(|all| {
        // Those that somebody else started may have any badge.
        let number = match all.ptys.first() {
            Some(first) if first.number == GIVEN => GIVEN,
            _ => request.badge as u32,
        };
        let grant = if number == GIVEN { all.given } else { all.own };
        let mut ptys = all.ptys.iter_mut();
        let pty = ptys.find(|pty| pty.number == number)?;
        Some(pty.answer(request, grant?.own, &mut all.page))
    });
    let (reply, extra) = answer.unwrap_or_else(|| {
        // Its terminal is gone.
        if let Some(handle) = request.capability {
            let _ = rt::object::delete(handle);
        }
        (message(REFUSED, [0; 4]), Extra::default())
    });
    // If this fails, it's only the caller's problem.
    let _ = reply_and_forget(reply, extra);
}

impl Pty {
    fn new(number: u32, size: Option<Size>, modes: Option<Modes>) -> Self {
        Self {
            number,
            input: Input::new(),
            output: Vec::new(),
            size,
            modes: modes.unwrap_or(Modes::LINES),
            shell: None,
            is_over: false,
        }
    }

    fn has_room(&self) -> bool {
        self.number == GIVEN || self.input.room() > 0
    }

    fn is_full(&self) -> bool {
        let enough = match self.number {
            GIVEN => ENOUGH,
            _ => ENOUGH_FOR_MANY,
        };
        self.output.len() >= enough
    }

    fn answer(&mut self, request: &Received, own: u64, page: &mut Page) -> (rt::Message, Extra) {
        let none = Extra::default();
        match self.input.answer(request, own) {
            Answer::Reply(reply, extra) => (reply, extra),
            Answer::Size => {
                let size = self.size.expect("nobody can call before that");
                let words = [size.columns.into(), size.rows.into(), 0, 0];
                (message(OK, words), none)
            }
            Answer::End => {
                self.is_over = true;
                (message(OK, [0; 4]), none)
            }
            Answer::Other => (message(self.take_text(request, page), [0; 4]), none),
        }
    }

    fn take_text(&mut self, request: &Received, page: &mut Page) -> u64 {
        let (space, _) = heap::source();
        let Some(text) = text::take(space, request, page) else {
            return REFUSED;
        };
        // Programs that go on after the shell have nobody who reads that.
        if self.is_over {
            return OK;
        }
        // As Linux does for programs that don't ask for something else.
        for part in text.split_inclusive(|byte| *byte == b'\n') {
            match part.strip_suffix(b"\n") {
                Some(line) => {
                    self.output.extend_from_slice(line);
                    self.output.extend_from_slice(b"\r\n");
                }
                None => self.output.extend_from_slice(part),
            }
        }
        OK
    }
}

/// See `pty.h`.
///
/// # Safety
/// `file` must be valid for a write, `name` must be null or have room for a name, and
/// `size` must be null or valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn forkpty(
    file: *mut i32,
    name: *mut c_char,
    _settings: *const c_void,
    size: *const Size,
) -> i32 {
    let _lock = lock::hold();
    if lock::is_on() || ALL.with(|all| all.given.is_none()) {
        return fail(Failure::NotPermitted);
    }
    if is_open() {
        return fail(Failure::TooManyOpen);
    }
    // SAFETY: the caller guarantees it.
    let size = unsafe { size.as_ref() }.copied();
    ALL.with(|all| all.ptys.push(Pty::new(GIVEN, size, None)));
    let number = add_new(What::Master(Master(GIVEN)), 0);
    if number < 0 {
        return number;
    }
    // SAFETY: the caller guarantees it. The other end has no name.
    unsafe {
        file.write(number);
        if !name.is_null() {
            name.write(0);
        }
    }
    crate::vfork::SOMEONE
}

/// Makes a terminal, and returns its number.
fn open(size: Option<Size>, modes: Option<Modes>) -> Result<u32, Failure> {
    let own = ALL.with(|all| {
        // Calls can only come from one of the two at a time.
        if all.ptys.first().is_some_and(|pty| pty.number == GIVEN) {
            return Err(Failure::NotPermitted);
        }
        match all.ptys.len() {
            MOST.. => Err(Failure::TooManyOpen),
            _ => Ok(all.own),
        }
    })?;
    if own.is_none() {
        let (_, memory) = heap::source();
        let own = make(memory, kind::ENDPOINT).map_err(|_| Failure::NoMemory)?;
        let calls = Calls::from(own);
        ALL.with(|all| all.own = Some(Grant { calls, own }));
    }
    let size = size.unwrap_or(Size {
        rows: 24,
        columns: 80,
        pixels: [0; 2],
    });
    let number = ALL.with(|all| {
        // An old one may still have callers, so no number comes twice.
        all.last += 1;
        all.ptys.push(Pty::new(all.last, Some(size), modes));
        all.last
    });
    // So that it takes calls.
    threads::wake_first();
    Ok(number)
}

/// See `pty.h`.
///
/// # Safety
/// `terminal` and `other` must be valid for a write, `name` must be null or have room for a
/// name, and the rest must be null or valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn openpty(
    terminal: *mut i32,
    other: *mut i32,
    name: *mut c_char,
    modes: *const Modes,
    size: *const Size,
) -> i32 {
    let _lock = lock::hold();
    // SAFETY: the caller guarantees it.
    let (size, modes) = unsafe { (size.as_ref().copied(), modes.as_ref().copied()) };
    let number = match open(size, modes) {
        Ok(number) => number,
        Err(why) => return fail(why),
    };
    let first = add_new(What::Master(Master(number)), 0);
    if first < 0 {
        return first;
    }
    let second = add_new(What::Shell(number), 0);
    if second < 0 {
        close(first);
        return second;
    }
    // SAFETY: as above.
    unsafe {
        terminal.write(first);
        other.write(second);
        if !name.is_null() {
            write_name(number, name);
        }
    }
    0
}

/// # Safety
/// There must be room for a name.
unsafe fn write_name(number: u32, to: *mut c_char) {
    let text = alloc::format!("/dev/pts/{number}\0");
    // SAFETY: the caller guarantees it.
    unsafe { to.copy_from_nonoverlapping(text.as_ptr().cast(), text.len()) };
}

static NAME: Local<[c_char; 24]> = Local::new([0; 24]);

/// The name of the other side, or none if this isn't a terminal. The next call writes over it.
pub fn name_of(open: &Open) -> Option<&'static CStr> {
    let number = match &open.what {
        What::Master(master) => master.number(),
        What::Shell(number) => *number,
        _ => return None,
    };
    let start = NAME.with(|name| {
        // SAFETY: it's long enough for any number.
        unsafe { write_name(number, name.as_mut_ptr()) };
        name.as_ptr()
    });
    // SAFETY: there is a name in it now, and it stays where it is.
    Some(unsafe { CStr::from_ptr(start) })
}

#[unsafe(no_mangle)]
extern "C" fn ptsname(number: i32) -> *const c_char {
    let _lock = lock::hold();
    match crate::descriptors::get(number) {
        Ok(open) if matches!(open.what, What::Master(_)) => {
            name_of(&open).map_or(core::ptr::null(), CStr::as_ptr)
        }
        Ok(_) => {
            fail(Failure::NotTerminal);
            core::ptr::null()
        }
        Err(why) => {
            fail(why);
            core::ptr::null()
        }
    }
}
