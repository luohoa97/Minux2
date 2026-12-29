//! Asks the user what a downloaded program may do, in front of everything else, and
//! remembers the answer. The shell that starts the program calls this, see
//! [`rt::permissions`].
//!
//! It shows one question at a time. Without one, it only waits for calls. It can't give
//! anyone anything: the shell does that, if the answer is yes.

#![no_std]
#![no_main]

extern crate alloc;

mod answers;
mod askers;

use abi::{Error, rights};
use alloc::{ffi::CString, string::String};
use answers::Answers;
use askers::{Askers, State};
use cairo as _;
use core::{
    cell::RefCell,
    ffi::{c_char, c_int},
    num::NonZeroU32,
    ptr::null,
};
use libwayland as _;
use minux_libc::{compositor::use_compositor, files};
use permissions_core::{Question, Record, list};
use pixman as _;
use rt::{
    Endpoint, Extra, Log, Message, Notification, Received,
    names::look_up,
    object::delete,
    permissions::{
        ALLOWED, ANSWER, ASK, Answer, CONNECT, CONNECTION, DENIED, FORGET, LIST, MAX_TEXT,
        NO_ANSWER, OK, REFUSED, TEXT, TO_ASK, TO_MANAGE, WAITING, label_for, split_label,
    },
    picker::{SHORT, bytes, words},
    reply_with,
    service::{self, CALLS, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 2;
const LOG: Log = Log(EXTRAS + 3);
/// The directory for the answers, to read and write.
const ANSWERS: Endpoint = Endpoint(EXTRAS + 4);
/// The directories with the fonts and with their settings, only to read.
const FONTS: Endpoint = Endpoint(EXTRAS + 5);
const FONT_SETTINGS: Endpoint = Endpoint(EXTRAS + 6);

struct Prompt {
    askers: Askers,
    answers: Answers,
    /// What the window shows, and the badge of whoever asks.
    shown: Option<(u64, Question)>,
    /// What C code reads.
    text: CString,
}

/// Only for the functions that C code calls, which can't get at anything else.
struct Shared(RefCell<Option<Prompt>>);

// SAFETY: this program has one thread.
unsafe impl Sync for Shared {}

static PROMPT: Shared = Shared(RefCell::new(None));

/// Never nests: nothing in [`Prompt`] calls C code of the window.
fn with<R>(f: impl FnOnce(&mut Prompt) -> R) -> R {
    let mut prompt = PROMPT.0.borrow_mut();
    f(prompt.as_mut().expect("it's there before any window"))
}

unsafe extern "C" {
    fn prompt_show() -> bool;
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => {
            let _ = LOG.line(format_args!("permissions: {error:?}"));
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
    // Init sets it for whoever is logged in.
    let user = rt::start::page()
        .variable("USER_ID")
        .ok_or(Error::BadArgument)?;
    let answers = Answers::new(ANSWERS, user, SPACE, MEMORY).map_err(|_| Error::Disconnected)?;
    *PROMPT.0.borrow_mut() = Some(Prompt {
        askers: Askers::default(),
        answers,
        shown: None,
        text: CString::default(),
    });
    service::ready()?;
    loop {
        let request = CALLS.recv_with(true)?;
        with(|prompt| prompt.answer(&request))?;
        while with(Prompt::choose) {
            // SAFETY: there is a question to show, and one at a time.
            if !unsafe { prompt_show() } {
                let _ = LOG.line(format_args!("permissions: can't show a question"));
            }
            // Also if the compositor ended the window.
            with(|prompt| prompt.finish(Answer::None));
        }
    }
}

impl Prompt {
    fn answer(&mut self, request: &Received) -> Result<(), Error> {
        let mut unused = request.capability;
        let mut made = None;
        let mut result = [0; 4];
        let Message { label, words } = request.message;
        let (label, length, place) = split_label(label);
        let label = if request.badge & CONNECTION == 0 {
            match (label, unused.take()) {
                (CONNECT, Some(notification)) if matches!(words[0], TO_ASK | TO_MANAGE) => {
                    made = self.askers.add(words[0], Notification(notification))?;
                    if made.is_some() { OK } else { REFUSED }
                }
                (_, other) => {
                    unused = other;
                    REFUSED
                }
            }
        } else {
            self.serve(request.badge, label, (length, place), words, &mut result)
        };
        let answer = Message {
            label,
            words: result,
        };
        let extra = Extra {
            send: made.map(|connection| (connection, rights::SEND | rights::GRANT)),
            accept: false,
        };
        // The caller may be gone.
        let _ = reply_with(answer, extra);
        for handle in [unused, made].into_iter().flatten() {
            delete(handle)?;
        }
        Ok(())
    }

    /// Answers someone with a connection. Returns the label, and changes the words.
    fn serve(
        &mut self,
        badge: u64,
        label: u64,
        (length, place): (usize, usize),
        input: [u64; 4],
        result: &mut [u64; 4],
    ) -> u64 {
        let Some(asker) = self.askers.find(badge) else {
            return REFUSED;
        };
        match (asker.purpose, label) {
            (_, TEXT) => {
                let fits = length <= SHORT && place <= asker.text.len();
                if !fits || place + length > MAX_TEXT {
                    return REFUSED;
                }
                asker.text.truncate(place);
                asker.text.extend(&bytes(input)[..length]);
                OK
            }
            (TO_ASK, ASK) => {
                // Whoever asks again only missed the reply.
                if matches!(asker.state, State::Nothing) {
                    let text = str::from_utf8(&asker.text).ok();
                    let Some(question) = text.and_then(Question::parse) else {
                        return REFUSED;
                    };
                    asker.state = State::Waiting(question);
                }
                OK
            }
            (TO_ASK, ANSWER) => match &asker.state {
                State::Nothing => REFUSED,
                State::Waiting(_) => WAITING,
                State::Done(Answer::Allowed) => ALLOWED,
                State::Done(Answer::Denied { is_old }) => {
                    result[0] = u64::from(*is_old);
                    DENIED
                }
                State::Done(Answer::None) => NO_ANSWER,
            },
            (TO_MANAGE, LIST) => {
                let from = input[0] as usize;
                if from == 0 {
                    match self.answers.all() {
                        Ok(records) => asker.text = list(&records).into_bytes(),
                        Err(_) => return REFUSED,
                    }
                }
                let rest = asker.text.get(from..).unwrap_or(&[]);
                let part = &rest[..rest.len().min(SHORT)];
                *result = words(part);
                label_for(OK, part.len(), 0)
            }
            (TO_MANAGE, FORGET) => {
                let name = String::from_utf8_lossy(&asker.text);
                match self.answers.forget(&name) {
                    Ok(count) => {
                        result[0] = count;
                        OK
                    }
                    Err(_) => REFUSED,
                }
            }
            _ => REFUSED,
        }
    }

    /// Answers calls as long as they come one right after the other.
    fn look(&mut self) {
        while let Ok(request) = CALLS.recv_for(true, NonZeroU32::MIN) {
            if self.answer(&request).is_err() {
                break;
            }
        }
        self.askers.drop_dead();
        let askers = &mut self.askers;
        self.shown
            .take_if(|(badge, _)| askers.find(*badge).is_none());
    }

    /// Picks the next question that the user has to see. Those that they answered before
    /// don't get that far, also if that was a moment ago for someone else.
    fn choose(&mut self) -> bool {
        self.askers.drop_dead();
        while let Some((badge, question)) = self.askers.next() {
            let Some(record) = self.answers.find(&question.id) else {
                self.shown = Some((badge, question));
                return true;
            };
            let answer = match record.is_allowed {
                true => Answer::Allowed,
                false => Answer::Denied { is_old: true },
            };
            self.tell(badge, answer);
        }
        false
    }

    fn tell(&mut self, badge: u64, answer: Answer) {
        if let Some(asker) = self.askers.find(badge) {
            asker.state = State::Done(answer);
        }
    }

    /// Takes what the user says to the question on the screen, if it's still there.
    fn finish(&mut self, answer: Answer) {
        let Some((badge, question)) = self.shown.take() else {
            return;
        };
        if answer != Answer::None {
            let is_allowed = answer == Answer::Allowed;
            let record = Record {
                question,
                is_allowed,
            };
            // Then it holds only this time.
            if let Err(why) = self.answers.keep(&record) {
                let _ = LOG.line(format_args!("permissions: can't keep an answer: {why:?}"));
            }
        }
        self.tell(badge, answer);
    }
}

// What `question.h` describes.

#[unsafe(no_mangle)]
extern "C" fn prompt_text(which: c_int) -> *const c_char {
    with(|prompt| {
        let Some((_, question)) = &prompt.shown else {
            // Those before are never missing.
            return if which < 3 { c"".as_ptr() } else { null() };
        };
        let text = match which {
            0 => question.title(),
            1 => question.origin(),
            2 => question.warning().into(),
            _ => match question.lines().into_iter().nth(which as usize - 3) {
                Some(line) => line,
                None => return null(),
            },
        };
        // Nothing in a question has zeros.
        prompt.text = CString::new(text).unwrap_or_default();
        prompt.text.as_ptr()
    })
}

#[unsafe(no_mangle)]
extern "C" fn prompt_answer(answer: c_int) {
    let answer = match answer {
        0 => Answer::Denied { is_old: false },
        1 => Answer::Allowed,
        _ => Answer::None,
    };
    with(|prompt| prompt.finish(answer));
}

#[unsafe(no_mangle)]
extern "C" fn prompt_look() {
    with(Prompt::look);
}

#[unsafe(no_mangle)]
extern "C" fn prompt_is_over() -> bool {
    with(|prompt| prompt.shown.is_none())
}

/// Logs text without the end of its line.
fn print(text: &[u8]) {
    for line in text.split(|byte| *byte == b'\n') {
        // The theme has no pointers for dragging things to other programs.
        if line.is_empty() || line.starts_with(b"could not load cursor") {
            continue;
        }
        let text = str::from_utf8(line).unwrap_or("not UTF-8");
        let _ = LOG.line(format_args!("permissions: {text}"));
    }
}
