//! Draws the question whether a downloaded program may do something, in front of everything
//! else, and says what the user chose. The service `give-permission` tells it what to draw,
//! see [`rt::permissions::Screen`], and decides what that means.
//!
//! If the service list gives it the bus, the desktop draws the question, see
//! [`desktop_window`]. Otherwise, it does that itself.
//!
//! It shows one question at a time. Without one, it only waits for calls. It has nothing
//! that it could give anyone, and doesn't know who asks.
//!
//! After a yes to a dangerous [`Action`], it tells the service for accounts. That one still says
//! no if the user has a password, because then only that counts, and the command `user` asks for
//! it.

#![no_std]
#![no_main]

extern crate alloc;

use abi::Error;
use alloc::{ffi::CString, string::String, vec::Vec};
use cairo as _;
use core::{
    cell::RefCell,
    ffi::{c_char, c_int},
    num::NonZeroU32,
    ptr::null,
};
use desktop_window::Desktop;
use libwayland as _;
use minux_libc::{compositor::use_compositor, files};
use permissions_core::window::{self, Outcome};
use pixman as _;
use rt::{
    Endpoint, Log, Message, Received,
    accounts::{Accounts, Action, Answer},
    names::look_up,
    object::delete,
    permissions::{
        ALLOWED, ANSWER, ASK, CANCEL, DENIED, MAX_TEXT, NO_ANSWER, OK, REFUSED, TEXT, WAITING,
        split_label,
    },
    picker::{SHORT, bytes},
    reply,
    service::{self, CALLS, EXTRAS},
    shell::{ACCOUNTS, BUS},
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

/// How often to look whether the user answered in the desktop's window, in milliseconds.
const LOOK_EVERY: NonZeroU32 = NonZeroU32::new(50).unwrap();
/// How often to ask for a window while the desktop still starts.
const MAX_TRIES: usize = 200;

struct Prompt {
    /// What the service sent so far.
    text: Vec<u8>,
    /// What the question is about, if it's not about a program.
    action: Option<Action>,
    /// Counts the questions.
    asked: u64,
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
    asked: 0,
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
    let mut desktop = match capability(BUS) {
        Ok(bus) => Some(Desktop::connect(window::NAME, Endpoint(bus), MEMORY)?),
        Err(_) => {
            use_compositor(look_up("compositor").map_err(|_| Error::BadArgument)?);
            for (path, contents) in weston_toolkit::FILES {
                files::add(path, contents).map_err(|_| Error::OutOfMemory)?;
            }
            fontconfig::use_fonts(FONTS, FONT_SETTINGS);
            xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;
            None
        }
    };
    service::ready()?;
    loop {
        let request = CALLS.recv_with(true)?;
        with(|prompt| prompt.answer(&request))?;
        if prompt_is_over() {
            continue;
        }
        if let Some(desktop) = &mut desktop {
            ask_desktop(desktop)?;
        } else {
            // SAFETY: there is a question to show, and one at a time.
            if !unsafe { prompt_show() } {
                let _ = LOG.line(format_args!("ask-permission: can't show a question"));
            }
            // Also if the compositor ended the window.
            with(|prompt| prompt.finish(NO_ANSWER));
        }
    }
}

/// Has the desktop show the question, until the user answers or nobody wants to know any more.
/// Answers calls meanwhile.
fn ask_desktop(desktop: &mut Desktop) -> Result<(), Error> {
    let (text, asked) = with(|prompt| (prompt.text.clone(), prompt.asked));
    let shown = String::from_utf8_lossy(&text);
    let mut tries = 0;
    desktop.show(|number| window::show(&shown, number))?;
    loop {
        match CALLS.recv_for(true, LOOK_EVERY) {
            Ok(request) => with(|prompt| prompt.answer(&request))?,
            Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
        // A new question can be there already, and an answer to the old one is none to that.
        if prompt_is_over() || with(|prompt| prompt.asked != asked) {
            return desktop.close();
        }
        let Some(answer) = desktop.answer()? else {
            continue;
        };
        let answer = match window::read(&answer) {
            Outcome::Allowed if confirm() => ALLOWED,
            Outcome::Denied => DENIED,
            Outcome::NotThere if tries < MAX_TRIES => {
                tries += 1;
                desktop.show(|number| window::show(&shown, number))?;
                continue;
            }
            Outcome::NotThere => {
                let _ = LOG.line(format_args!(
                    "ask-permission: the desktop shows no question"
                ));
                NO_ANSWER
            }
            Outcome::Allowed | Outcome::Nothing => NO_ANSWER,
        };
        with(|prompt| prompt.finish(answer));
        return Ok(());
    }
}

/// Tells the service for accounts that the user wants the action, if it's about one. Returns
/// whether that's enough.
fn confirm() -> bool {
    let Some(action) = with(|prompt| prompt.action) else {
        return true;
    };
    let accounts = capability(ACCOUNTS).map(Endpoint).map(Accounts);
    accounts.is_ok_and(|accounts| accounts.confirm(action, &[]) == Ok(Answer::Done))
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
                self.asked += u64::from(is_over);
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
        1 if confirm() => ALLOWED,
        _ => NO_ANSWER,
    };
    with(|prompt| prompt.finish(answer));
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
