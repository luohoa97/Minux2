//! `forkpty`, for programs that are the terminal of others. The other end is an endpoint
//! that init handed out as "console", and speaks what [`rt::terminal`] describes. So
//! nothing forks, and a program can only be a terminal if init said so. It must not have
//! threads.

use crate::{
    Local,
    descriptors::{Open, What, add_new, fail},
    events::{HANG_UP, IN, OUT, wait_until_ready},
    files::Failure,
    heap, lock, news,
    posix::{EINVAL, set_errno},
};
use abi::{Error, FRAME_SIZE};
use alloc::{boxed::Box, vec::Vec};
use core::{
    ffi::{c_char, c_void},
    num::NonZeroU32,
};
use rt::{
    Event, Extra, Received, clock,
    service::Calls,
    terminal::{Answer, Input, message, reply_and_forget},
    text::{self, OK, REFUSED},
};

/// How much text can wait for the terminal. A program that writes more has to wait.
const ENOUGH: usize = 4096;
/// How often to look for calls while the program has other work, in milliseconds.
const LOOK_EVERY: u64 = 10;

const TIOCGWINSZ: u64 = 0x5413;
const TIOCSWINSZ: u64 = 0x5414;

/// What init gave this program to be a terminal.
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
    grant: Grant,
    input: Input,
    /// What programs wrote and the terminal has not read.
    output: Vec<u8>,
    /// Until there is one, programs that call have to wait.
    size: Option<Size>,
    /// The shell is done.
    is_over: bool,
    last_look: u64,
    page: [u8; FRAME_SIZE as usize],
}

static GRANT: Local<Option<Grant>> = Local::new(None);
static PTY: Local<Option<Box<Pty>>> = Local::new(None);

/// Lets C code be the terminal of the programs that call this endpoint. `own` is a
/// handle to it with the send and the grant right.
pub fn use_console(calls: Calls, own: u64) {
    GRANT.with(|grant| *grant = Some(Grant { calls, own }));
}

/// The open file for the terminal's side. There is at most one.
pub struct Master(());

impl Drop for Master {
    fn drop(&mut self) {
        PTY.with(|pty| *pty = None);
    }
}

impl Master {
    pub fn ready(&self) -> u32 {
        with(|pty| match (pty.output.is_empty(), pty.is_over) {
            (false, _) => IN | OUT,
            (true, false) => OUT,
            (true, true) => HANG_UP,
        })
    }

    pub fn read(&self, open: &Open, to: &mut [u8]) -> Result<usize, Failure> {
        loop {
            let count = with(|pty| {
                let count = pty.output.len().min(to.len());
                to[..count].copy_from_slice(&pty.output[..count]);
                pty.output.drain(..count);
                (count > 0 || pty.is_over).then_some(count)
            });
            match count {
                Some(count) => return Ok(count),
                None if open.is_impatient.get() => return Err(Failure::TryAgain),
                None => wait_until_ready(open, IN)?,
            }
        }
    }

    /// If nobody reads what someone types, it gets lost at some point, as on Linux.
    pub fn write(&self, typed: &[u8]) -> usize {
        with(|pty| pty.input.push(typed));
        typed.len()
    }

    /// # Safety
    /// `argument` must be valid for the request.
    pub unsafe fn control(&self, request: u64, argument: *mut c_void) -> i32 {
        let argument = argument.cast::<Size>();
        with(|pty| {
            match (request, pty.size) {
                (TIOCSWINSZ, old) => {
                    // SAFETY: the caller guarantees it.
                    let new = unsafe { argument.read() };
                    pty.size = Some(new);
                    if old != Some(new) {
                        pty.input.resized();
                    }
                }
                // SAFETY: as above.
                (TIOCGWINSZ, Some(size)) => unsafe { argument.write(size) },
                _ => return set_errno(EINVAL),
            }
            0
        })
    }
}

fn with<R>(f: impl FnOnce(&mut Pty) -> R) -> R {
    PTY.with(|pty| f(pty.as_mut().expect("it's there while the file is")))
}

/// Whether other programs can call this one.
pub fn is_open() -> bool {
    PTY.with(|pty| pty.is_some())
}

/// Like [`news::wait`], but also takes what programs write.
pub fn wait(limit: u64) -> u64 {
    let news = news::notification();
    PTY.with(|pty| {
        let limit = NonZeroU32::new(u32::try_from(limit).unwrap_or(u32::MAX));
        let (Some(pty), Ok(news), Some(limit)) = (pty, news, limit) else {
            return news::wait(limit.map_or(0, |limit| limit.get().into()));
        };
        if !pty.takes_calls() {
            return news::wait(limit.get().into());
        }
        let calls = pty.grant.calls;
        match calls.recv_or_wait(true, news, Some(limit)) {
            Ok(Event::Call(request)) => {
                pty.answer(&request);
                pty.take_calls();
            }
            Ok(Event::Bits(bits)) => return bits,
            Err(Error::TimedOut) => {}
            // It can't be, but then this must not spin.
            Err(_) => rt::sleep(1),
        }
        0
    })
}

/// Takes what programs write, without waiting much.
pub fn look() {
    PTY.with(|pty| {
        if let Some(pty) = pty
            && clock() >= pty.last_look + LOOK_EVERY
        {
            pty.take_calls();
        }
    });
}

impl Pty {
    fn takes_calls(&self) -> bool {
        self.size.is_some() && !self.is_over && self.output.len() < ENOUGH
    }

    /// Answers calls as long as they come one right after the other.
    fn take_calls(&mut self) {
        while self.takes_calls()
            && let Ok(request) = self.grant.calls.recv_for(true, NonZeroU32::MIN)
        {
            self.answer(&request);
        }
        self.last_look = clock();
    }

    fn answer(&mut self, request: &Received) {
        let none = Extra::default();
        let (reply, extra) = match self.input.answer(request, self.grant.own) {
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
            Answer::Other => (message(self.take_text(request), [0; 4]), none),
        };
        // If this fails, it's only the caller's problem.
        let _ = reply_and_forget(reply, extra);
    }

    fn take_text(&mut self, request: &Received) -> u64 {
        let (space, _) = heap::source();
        let Some(text) = text::take(space, request, &mut self.page) else {
            return REFUSED;
        };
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
    let Some(grant) = GRANT.with(|grant| *grant).filter(|_| !lock::is_on()) else {
        return fail(Failure::NotPermitted);
    };
    if is_open() {
        return fail(Failure::TooManyOpen);
    }
    let pty = Pty {
        grant,
        input: Input::new(),
        output: Vec::new(),
        // SAFETY: the caller guarantees it.
        size: unsafe { size.as_ref() }.copied(),
        is_over: false,
        last_look: 0,
        page: [0; FRAME_SIZE as usize],
    };
    PTY.with(|this| *this = Some(Box::new(pty)));
    let number = add_new(What::Master(Master(())), 0);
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
