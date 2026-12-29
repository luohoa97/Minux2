//! Draws the question whether a downloaded program may do something, in front of everything
//! else, and says what the user chose. The service `give-permission` tells it what to draw,
//! see [`rt::permissions::Screen`], and decides what that means.
//!
//! It shows one question at a time. Without one, it only waits for calls. It has nothing
//! that it could give anyone, and doesn't know who asks.
//!
//! Before a dangerous [`Action`], it also asks the service for accounts whether it's the user
//! who answers. That one decides, and doesn't say how it knows. Without its yes, the action
//! can't happen, whatever this program says.

#![no_std]
#![no_main]

extern crate alloc;

use abi::Error;
use alloc::{ffi::CString, string::String, vec::Vec};
use cairo as _;
use core::{
    cell::RefCell,
    ffi::{CStr, c_char, c_int},
    num::NonZeroU32,
    ptr::null,
};
use libwayland as _;
use minux_libc::{compositor::use_compositor, files};
use pixman as _;
use rt::{
    Endpoint, Log, Message, Received,
    accounts::{Accounts, Action, Answer, flags},
    names::look_up,
    object::delete,
    permissions::{
        ALLOWED, ANSWER, ASK, CANCEL, DENIED, MAX_TEXT, NO_ANSWER, OK, REFUSED, TEXT, WAITING,
        split_label,
    },
    picker::{SHORT, bytes},
    reply,
    service::{self, CALLS, EXTRAS},
    shell::ACCOUNTS,
    start::capability,
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
const LOG: Log = Log(EXTRAS + 2);
/// The directories with the fonts and with their settings, only to read.
const FONTS: Endpoint = Endpoint(EXTRAS + 3);
const FONT_SETTINGS: Endpoint = Endpoint(EXTRAS + 4);

struct Prompt {
    /// What the service sent so far.
    text: Vec<u8>,
    /// What the question is about, if the user has to prove that it's them.
    action: Option<Action>,
    /// The label that says how the question went.
    state: u64,
    /// A line of the text for C code.
    line: Option<CString>,
}

/// Only for the functions that C code calls, which can't get at anything else.
struct Shared(RefCell<Prompt>);

// SAFETY: this program has one thread.
unsafe impl Sync for Shared {}

static PROMPT: Shared = Shared(RefCell::new(Prompt {
    text: Vec::new(),
    action: None,
    state: NO_ANSWER,
    line: None,
}));

/// Never nests: nothing in [`Prompt`] calls C code of the window.
fn with<R>(f: impl FnOnce(&mut Prompt) -> R) -> R {
    f(&mut PROMPT.0.borrow_mut())
}

unsafe extern "C" {
    fn prompt_show() -> bool;
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => {
            let _ = LOG.line(format_args!("ask-permission: {error:?}"));
            1
        }
    }
}

fn run() -> Result<(), Error> {
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(SPACE, MEMORY, print) }?;
    use_compositor(look_up("compositor").map_err(|_| Error::BadArgument)?);
    for (path, contents) in weston_toolkit::FILES {
        files::add(path, contents).map_err(|_| Error::OutOfMemory)?;
    }
    fontconfig::use_fonts(FONTS, FONT_SETTINGS);
    xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;
    service::ready()?;
    loop {
        let request = CALLS.recv_with(true)?;
        with(|prompt| prompt.answer(&request))?;
        if !prompt_is_over() {
            // SAFETY: there is a question to show, and one at a time.
            if !unsafe { prompt_show() } {
                let _ = LOG.line(format_args!("ask-permission: can't show a question"));
            }
            // Also if the compositor ended the window.
            with(|prompt| prompt.finish(NO_ANSWER));
        }
    }
}

impl Prompt {
    fn answer(&mut self, request: &Received) -> Result<(), Error> {
        let Message { label, words } = request.message;
        let (label, length, place) = split_label(label);
        let is_over = self.state != WAITING;
        let label = match label {
            TEXT if is_over => {
                let fits = length <= SHORT && place <= self.text.len();
                if fits && place + length <= MAX_TEXT {
                    self.text.truncate(place);
                    self.text.extend(&bytes(words)[..length]);
                    OK
                } else {
                    REFUSED
                }
            }
            // The same again while it's there only means that the reply was late.
            ASK => {
                self.action = Action::from_words(words);
                self.state = WAITING;
                OK
            }
            ANSWER => self.state,
            CANCEL => {
                self.state = NO_ANSWER;
                OK
            }
            _ => REFUSED,
        };
        // The caller may be gone.
        let _ = reply(Message {
            label,
            ..Message::default()
        });
        request.capability.map_or(Ok(()), delete)
    }

    fn finish(&mut self, answer: u64) {
        if self.state == WAITING {
            self.state = answer;
        }
    }

    fn line(&self, number: usize) -> Option<&str> {
        str::from_utf8(&self.text).ok()?.lines().nth(number)
    }
}

// What `question.h` describes.

#[unsafe(no_mangle)]
extern "C" fn prompt_text(which: c_int) -> *const c_char {
    with(|prompt| {
        let text = match prompt.line(which as usize) {
            Some(line) => String::from(line),
            // Those before are never missing.
            None if which < 3 => String::new(),
            None => return null(),
        };
        // The service puts no zeros in there.
        let text = CString::new(text).unwrap_or_default();
        prompt.line.insert(text).as_ptr()
    })
}

#[unsafe(no_mangle)]
extern "C" fn prompt_answer(answer: c_int) {
    let answer = match answer {
        0 => DENIED,
        1 => ALLOWED,
        _ => NO_ANSWER,
    };
    with(|prompt| prompt.finish(answer));
}

fn accounts() -> Option<Accounts> {
    capability(ACCOUNTS).ok().map(Endpoint).map(Accounts)
}

#[unsafe(no_mangle)]
extern "C" fn prompt_needs_password() -> bool {
    let is_dangerous = with(|prompt| prompt.action.is_some());
    let has_password = |accounts: Accounts| {
        let mut all = accounts.list();
        let here = all.find(|listed| listed.flags & flags::IS_HERE != 0);
        here.is_some_and(|listed| listed.flags & flags::HAS_PASSWORD != 0)
    };
    is_dangerous && accounts().is_some_and(has_password)
}

/// # Safety
/// `password` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn prompt_check(password: *const c_char) -> c_int {
    let Some(action) = with(|prompt| prompt.action) else {
        return 0;
    };
    // SAFETY: the caller guarantees it.
    let password = unsafe { CStr::from_ptr(password) }.to_bytes();
    match accounts().map(|accounts| accounts.confirm(action, password)) {
        Some(Ok(Answer::Done)) => 0,
        Some(Ok(Answer::WrongPassword)) => 1,
        Some(Ok(Answer::TooOften)) => 2,
        _ => 3,
    }
}

/// Answers calls as long as they come one right after the other.
#[unsafe(no_mangle)]
extern "C" fn prompt_look() {
    while let Ok(request) = CALLS.recv_for(true, NonZeroU32::MIN) {
        if with(|prompt| prompt.answer(&request)).is_err() {
            break;
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn prompt_is_over() -> bool {
    with(|prompt| prompt.state != WAITING)
}

/// Logs text without the end of its line.
fn print(text: &[u8]) {
    for line in text.split(|byte| *byte == b'\n') {
        // The theme has no pointers for dragging things to other programs.
        if line.is_empty() || line.starts_with(b"could not load cursor") {
            continue;
        }
        let text = str::from_utf8(line).unwrap_or("not UTF-8");
        let _ = LOG.line(format_args!("ask-permission: {text}"));
    }
}
