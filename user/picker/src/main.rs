//! The picker. A program that wants to save something asks here, and the user picks where.
//! The program gets that one file, and learns nothing about any other. See [`rt::picker`].
//!
//! It shows one window at a time. Without one, it only waits for calls.

#![no_std]
#![no_main]

extern crate alloc;

mod home;
mod programs;

use abi::{Error, rights};
use alloc::{ffi::CString, format, string::String};
use cairo as _;
use core::{
    cell::RefCell,
    ffi::{CStr, c_char, c_int},
    num::NonZeroU32,
};
use home::Home;
use libwayland as _;
use minux_libc::{compositor::use_compositor, files};
use picker_core::Dialog;
use pixman as _;
use programs::{Answer, Programs};
use rt::{
    Endpoint, Extra, Log, Message, Notification, Received,
    files::Failure,
    names::look_up,
    object::delete,
    picker::{
        ANSWER, BUSY, CANCELLED, FORGET, INTRODUCE, MAX_SUGGESTION, MAY_INTRODUCE, OK, REFUSED,
        SAVE, SHORT, SUGGEST, WAITING, bytes,
    },
    reply_with,
    service::{self, CALLS, EXTRAS},
    start,
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 2;
const LOG: Log = Log(EXTRAS + 3);
/// The directory with those of all users, to read and write.
const USERS: Endpoint = Endpoint(EXTRAS + 4);
const USERS_PATH: &str = "/var/users/";
/// The directories with the fonts and with their settings, only to read.
const FONTS: Endpoint = Endpoint(EXTRAS + 5);
const FONT_SETTINGS: Endpoint = Endpoint(EXTRAS + 6);

/// Where the window starts, in the user's own directory.
const START: &str = "Downloads";

struct Picker {
    programs: Programs,
    home: Home,
    /// The window, and the badge of the program that it's for.
    dialog: Option<(Dialog, u64)>,
    /// What C code reads.
    text: CString,
}

/// Only for the functions that C code calls, which can't get at anything else.
struct Shared(RefCell<Option<Picker>>);

// SAFETY: this program has one thread.
unsafe impl Sync for Shared {}

static PICKER: Shared = Shared(RefCell::new(None));

/// Never nests: nothing in [`Picker`] calls C code of the window.
fn with<R>(f: impl FnOnce(&mut Picker) -> R) -> R {
    let mut picker = PICKER.0.borrow_mut();
    f(picker.as_mut().expect("it's there before any window"))
}

/// The same for what is in the window. The default is for when it's closing.
fn with_dialog<R: Default>(f: impl FnOnce(&mut Dialog) -> R) -> R {
    with(|picker| match &mut picker.dialog {
        Some((dialog, _)) => f(dialog),
        None => R::default(),
    })
}

unsafe extern "C" {
    fn picker_show() -> bool;
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => {
            let _ = LOG.line(format_args!("picker: {error:?}"));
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
    let home = start::variable("HOME").and_then(|home| home.strip_prefix(USERS_PATH));
    let home = home.ok_or(Error::BadArgument)?;
    let home = Home::new(USERS, home, SPACE, MEMORY).map_err(|_| Error::Disconnected)?;
    *PICKER.0.borrow_mut() = Some(Picker {
        programs: Programs::default(),
        home,
        dialog: None,
        text: CString::default(),
    });
    service::ready()?;
    loop {
        let request = CALLS.recv_with(true)?;
        with(|picker| picker.answer(&request))?;
        // SAFETY: there is a window to show, and one at a time.
        if with(|picker| picker.dialog.is_some()) && !unsafe { picker_show() } {
            let _ = LOG.line(format_args!("picker: can't open a window"));
            with(|picker| picker.close(Answer::Nothing));
        }
    }
}

impl Picker {
    fn answer(&mut self, request: &Received) -> Result<(), Error> {
        let mut unused = request.capability;
        let mut send = None;
        let mut made = None;
        let Message { label, words } = request.message;
        let length = (label >> 32) as usize;
        let label = match (request.badge, label & 0xffff_ffff) {
            (MAY_INTRODUCE, INTRODUCE) => match unused.take() {
                Some(notification) => {
                    let name = bytes(words);
                    let name = name.split(|byte| *byte == 0).next().unwrap_or(&[]);
                    let name = String::from_utf8_lossy(name).into_owned();
                    made = self.programs.add(name, Notification(notification))?;
                    send = made.map(|connection| (connection, rights::SEND | rights::GRANT));
                    if made.is_some() { OK } else { BUSY }
                }
                None => REFUSED,
            },
            (badge, label) => match self.programs.find(badge) {
                None => REFUSED,
                Some(program) => match label {
                    SUGGEST
                        if length <= SHORT
                            && program.suggestion.len() + length <= MAX_SUGGESTION =>
                    {
                        program.suggestion.extend(&bytes(words)[..length]);
                        OK
                    }
                    SAVE if self.dialog.is_some() => BUSY,
                    SAVE => {
                        program.set_answer(Answer::Waiting);
                        let name = program.name.clone();
                        self.home.prepare(START);
                        let dialog = Dialog::new(name, &program.suggestion, START);
                        self.dialog = Some((dialog, badge));
                        self.list();
                        OK
                    }
                    ANSWER => match core::mem::replace(&mut program.answer, Answer::Nothing) {
                        Answer::Nothing => REFUSED,
                        Answer::Waiting => {
                            program.answer = Answer::Waiting;
                            WAITING
                        }
                        Answer::Cancelled => CANCELLED,
                        Answer::File(grant) => {
                            made = Some(grant.0);
                            send = Some((grant.0, rights::SEND));
                            OK
                        }
                    },
                    FORGET => {
                        program.forget();
                        self.dialog.take_if(|(_, whose)| *whose == badge);
                        OK
                    }
                    _ => REFUSED,
                },
            },
        };
        let answer = Message {
            label,
            ..Message::default()
        };
        let extra = Extra {
            send,
            accept: false,
        };
        // The caller may be gone.
        let _ = reply_with(answer, extra);
        for handle in [unused, made].into_iter().flatten() {
            delete(handle)?;
        }
        Ok(())
    }

    /// Answers calls as long as they come one right after the other.
    fn look(&mut self) {
        while let Ok(request) = CALLS.recv_for(true, NonZeroU32::MIN) {
            if self.answer(&request).is_err() {
                break;
            }
        }
        self.programs.drop_dead();
        let programs = &mut self.programs;
        self.dialog
            .take_if(|(_, whose)| programs.find(*whose).is_none());
    }

    fn close(&mut self, answer: Answer) {
        let whose = self.dialog.take().map(|(_, badge)| badge);
        match whose.and_then(|badge| self.programs.find(badge)) {
            Some(program) => program.set_answer(answer),
            None => {
                if let Answer::File(grant) = answer {
                    let _ = delete(grant.0);
                }
            }
        }
    }

    /// Reads the directory that the window shows.
    fn list(&mut self) {
        let Some((dialog, _)) = &mut self.dialog else {
            return;
        };
        match self.home.list(&dialog.directory()) {
            Ok(items) => dialog.show(items),
            Err(why) => {
                dialog.show([].into());
                dialog.say(reason(why));
            }
        }
    }

    fn save(&mut self) {
        let Some((dialog, _)) = &mut self.dialog else {
            return;
        };
        let replace = dialog.asks_to_replace();
        let Some(path) = dialog.file() else {
            return;
        };
        match self.home.make_file(&path, replace) {
            Ok(grant) => self.close(Answer::File(grant)),
            Err(Failure::Exists | Failure::IsDirectory) if self.home.is_directory(&path) => {
                dialog.say("There is a directory with this name.");
            }
            Err(Failure::Exists) => dialog.ask_to_replace(),
            Err(why) => dialog.say(reason(why)),
        }
    }
}

fn reason(why: Failure) -> &'static str {
    match why {
        Failure::NotFound | Failure::NotDirectory => "This directory is gone.",
        Failure::NotAllowed => "Nobody can write here.",
        Failure::NoSpace => "The disk is full.",
        Failure::NameTooLong => "This name is too long.",
        _ => "The disk doesn't answer.",
    }
}

// What `dialog.h` describes.

#[unsafe(no_mangle)]
extern "C" fn picker_text(which: c_int) -> *const c_char {
    with(|picker| {
        let text = match (&picker.dialog, which) {
            (None, _) => String::new(),
            (Some((dialog, _)), 0) => format!("{} wants to save a file", dialog.program()),
            (Some((dialog, _)), 1) if dialog.is_at_top() => "~".into(),
            (Some((dialog, _)), 1) => format!("~/{}", dialog.directory()),
            (Some((dialog, _)), 2) => dialog.name.text().into(),
            (Some((dialog, _)), _) => dialog.message().into(),
        };
        // Neither names nor messages have zeros.
        picker.text = CString::new(text).unwrap_or_default();
        picker.text.as_ptr()
    })
}

/// # Safety
/// `is_directory` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn picker_item(number: c_int, is_directory: *mut bool) -> *const c_char {
    let item = with_dialog(|dialog| dialog.items().get(number as usize).cloned());
    let (name, is) = item.map_or_else(Default::default, |item| (item.name, item.is_directory));
    // SAFETY: the caller guarantees it.
    unsafe { is_directory.write(is) };
    with(|picker| {
        picker.text = CString::new(name).unwrap_or_default();
        picker.text.as_ptr()
    })
}

#[unsafe(no_mangle)]
extern "C" fn picker_items() -> c_int {
    with_dialog(|dialog| dialog.items().len() as c_int)
}

#[unsafe(no_mangle)]
extern "C" fn picker_cursor() -> c_int {
    with_dialog(|dialog| dialog.name.cursor() as c_int)
}

#[unsafe(no_mangle)]
extern "C" fn picker_selected() -> c_int {
    with_dialog(|dialog| dialog.name.selected() as c_int)
}

#[unsafe(no_mangle)]
extern "C" fn picker_is_at_top() -> bool {
    with_dialog(|dialog| dialog.is_at_top())
}

#[unsafe(no_mangle)]
extern "C" fn picker_asks_to_replace() -> bool {
    with_dialog(|dialog| dialog.asks_to_replace())
}

/// # Safety
/// `text` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn picker_type(text: *const c_char) {
    // SAFETY: the caller guarantees it.
    let text = unsafe { CStr::from_ptr(text) }.to_str().unwrap_or("");
    with_dialog(|dialog| {
        dialog.name.insert(text);
        dialog.changed();
    });
}

#[unsafe(no_mangle)]
extern "C" fn picker_key(key: c_int) {
    with_dialog(|dialog| {
        match key {
            0 => dialog.name.backspace(),
            1 => dialog.name.delete(),
            2 => dialog.name.left(),
            3 => dialog.name.right(),
            4 => dialog.name.home(),
            _ => dialog.name.end(),
        }
        dialog.changed();
    });
}

#[unsafe(no_mangle)]
extern "C" fn picker_go_up() {
    with_dialog(Dialog::go_up);
    with(Picker::list);
}

#[unsafe(no_mangle)]
extern "C" fn picker_choose(number: c_int) -> bool {
    let moved = with_dialog(|dialog| dialog.choose(number as usize));
    if moved {
        with(Picker::list);
    }
    moved
}

#[unsafe(no_mangle)]
extern "C" fn picker_save() {
    with(Picker::save);
}

#[unsafe(no_mangle)]
extern "C" fn picker_cancel() {
    with(|picker| picker.close(Answer::Cancelled));
}

#[unsafe(no_mangle)]
extern "C" fn picker_look() {
    with(Picker::look);
}

#[unsafe(no_mangle)]
extern "C" fn picker_is_over() -> bool {
    with(|picker| picker.dialog.is_none())
}

/// Logs text without the end of its line.
fn print(text: &[u8]) {
    for line in text.split(|byte| *byte == b'\n') {
        // The theme has no pointers for dragging things to other programs.
        if line.is_empty() || line.starts_with(b"could not load cursor") {
            continue;
        }
        let text = str::from_utf8(line).unwrap_or("not UTF-8");
        let _ = LOG.line(format_args!("picker: {text}"));
    }
}
