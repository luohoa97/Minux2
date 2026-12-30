//! The picker. A program that wants to save or open something asks here, and the user picks.
//! The program gets that one file, and learns nothing about any other. See [`rt::picker`].
//!
//! It shows one window at a time. Without one, it only waits for calls. If the service list
//! gives it the bus, the desktop draws that window, see [`desktop_window`]. Otherwise, it draws one.

#![no_std]
#![no_main]

extern crate alloc;

mod drops;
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
use desktop_window::Desktop;
use drops::{Given, Waiting, picked_number};
use home::{Home, Old};
use libwayland as _;
use minux_libc::{compositor::use_compositor, files};
use picker_core::{
    Dialog,
    desktop::{NAME as DESKTOP, Outcome, read, show},
    directory_of,
};
use pixman as _;
use programs::{Answer, FOR_PORTAL, Program, Programs};
use rt::{
    Endpoint, Extra, Log, Message, Notification, Received,
    files::{Failure, is_private},
    names::look_up,
    object::delete,
    picker::{
        AND_READ, ANSWER, ASK_FOR, BUSY, CANCELLED, DIRECTORY, FINISH, FORGET, GIVE, GIVE_PATH,
        INTRODUCE, IS_PATH, KEEP, MAX_SUGGESTION, MAY_ASK_FOR, MAY_INTRODUCE, NAME, NEXT,
        NEXT_PATH, OK, ONLY_READS, OPEN, RECEIVE, REFUSED, SAVE, SHORT, SUGGEST, TAKE, WAITING,
        bytes,
    },
    reply_with,
    service::{self, CALLS, EXTRAS},
    shell::BUS,
    start::{capability, variable},
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 2;
const LOG: Log = Log(EXTRAS + 3);
/// The user's own directory, to read and write.
const HOME: Endpoint = Endpoint(EXTRAS + 4);
/// The directories with the fonts and with their settings, only to read.
const FONTS: Endpoint = Endpoint(EXTRAS + 5);
const FONT_SETTINGS: Endpoint = Endpoint(EXTRAS + 6);

/// Where the window starts for what a program only saves, in the user's own directory.
const START: &str = "Downloads";

/// How often to look whether the user answered in the desktop's window, in milliseconds.
const LOOK_EVERY: NonZeroU32 = NonZeroU32::new(50).unwrap();
/// How often to ask for a window while the desktop still starts.
const MAX_TRIES: usize = 200;

struct Picker {
    programs: Programs,
    home: Home,
    /// The directory of the last document that someone opened or saved.
    last: String,
    /// The window, and the badge of the program that it's for.
    dialog: Option<(Dialog, u64)>,
    /// What someone dragged somewhere, until the other program gets it.
    dragged: Waiting,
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
    let mut desktop = match capability(BUS) {
        Ok(bus) => Some(Desktop::connect(DESKTOP, Endpoint(bus), MEMORY)?),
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
    let home = Home::new(HOME, SPACE, MEMORY).map_err(|_| Error::Disconnected)?;
    *PICKER.0.borrow_mut() = Some(Picker {
        programs: Programs::default(),
        home,
        last: String::new(),
        dialog: None,
        dragged: Waiting::default(),
        text: CString::default(),
    });
    service::ready()?;
    loop {
        let request = CALLS.recv_with(true)?;
        with(|picker| picker.answer(&request))?;
        if with(|picker| picker.dialog.is_none()) {
            continue;
        }
        if let Some(desktop) = &mut desktop {
            ask_desktop(desktop)?;
            continue;
        }
        // SAFETY: there is a window to show, and one at a time.
        if !unsafe { picker_show() } {
            let _ = LOG.line(format_args!("picker: can't open a window"));
            with(|picker| picker.close(Answer::Nothing));
        }
    }
}

/// Has the desktop show the window, until the user answers or nobody wants to know any more.
/// Answers calls meanwhile.
fn ask_desktop(desktop: &mut Desktop) -> Result<(), Error> {
    let home = variable("HOME").ok_or(Error::BadArgument)?;
    let mut tries = 0;
    with(|picker| picker.show_in(desktop, home))?;
    loop {
        match CALLS.recv_for(true, LOOK_EVERY) {
            Ok(request) => with(|picker| picker.answer(&request))?,
            Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
        with(Picker::drop_dead);
        if with(|picker| picker.dialog.is_none()) {
            return desktop.close();
        }
        let answer = desktop.answer()?;
        let is_directory = with_dialog(|dialog| dialog.wants_directory());
        let answer = match answer.map(|answer| read(&answer, home, is_directory)) {
            None => continue,
            Some(Outcome::Picked(path)) => match with(|picker| picker.finish(path)) {
                Ok(()) => return Ok(()),
                Err(why) => {
                    with_dialog(|dialog| dialog.say(reason(why)));
                    None
                }
            },
            Some(Outcome::Elsewhere) => {
                with_dialog(|dialog| {
                    dialog.say(match dialog.wants_directory() {
                        true => "Pick a folder in your own directory.",
                        false => "Only files in your own directory work.",
                    });
                });
                None
            }
            Some(Outcome::NotThere) if tries < MAX_TRIES => {
                tries += 1;
                None
            }
            Some(Outcome::Cancelled) => Some(Answer::Cancelled),
            Some(Outcome::NotThere | Outcome::Failed) => {
                let _ = LOG.line(format_args!("picker: the desktop shows no window"));
                Some(Answer::Nothing)
            }
        };
        match answer {
            Some(answer) => {
                with(|picker| picker.close(answer));
                return Ok(());
            }
            // Once more, and the title says why.
            None => with(|picker| picker.show_in(desktop, home))?,
        }
    }
}

impl Picker {
    fn answer(&mut self, request: &Received) -> Result<(), Error> {
        let mut unused = request.capability;
        let mut send = None;
        let mut made = None;
        let mut reply = [0; 4];
        let Message { label, words } = request.message;
        let length = (label >> 32) as usize;
        let label = match (request.badge, label & 0xffff_ffff) {
            (MAY_INTRODUCE, INTRODUCE) => match unused.take() {
                Some(notification) => {
                    let name = bytes(words);
                    let name = name.split(|byte| *byte == 0).next().unwrap_or(&[]);
                    let name = String::from_utf8_lossy(name).into_owned();
                    let only_reads = length as u64 & ONLY_READS != 0;
                    let notification = Notification(notification);
                    let added = self.programs.add(name, only_reads, notification)?;
                    if let Some((connection, number)) = added {
                        made = Some(connection);
                        reply[0] = number;
                    }
                    send = made.map(|connection| (connection, rights::SEND | rights::GRANT));
                    if made.is_some() { OK } else { BUSY }
                }
                None => REFUSED,
            },
            (MAY_ASK_FOR, ASK_FOR) => {
                made = self.programs.ask_for(words[0])?;
                send = made.map(|connection| (connection, rights::SEND));
                if made.is_some() { OK } else { REFUSED }
            }
            (badge, label) => match self.programs.find(badge & !FOR_PORTAL) {
                None => REFUSED,
                Some(program) => match label {
                    SUGGEST
                        if length <= SHORT
                            && program.suggestion.len() + length <= MAX_SUGGESTION =>
                    {
                        program.suggestion.extend(&bytes(words)[..length]);
                        OK
                    }
                    SAVE | OPEN if self.dialog.is_some() => BUSY,
                    SAVE => {
                        program.set_answer(Answer::Waiting);
                        program.and_read = words[0] & AND_READ != 0;
                        let name = program.name.clone();
                        self.home.prepare(START);
                        let start = if words[0] & IS_PATH != 0 {
                            place(&mut self.home, &program.suggestion)
                        } else if program.and_read {
                            &self.last
                        } else {
                            START
                        };
                        let dialog = Dialog::new(name, &program.suggestion, start);
                        let dialog = match words[0] & KEEP {
                            0 => dialog,
                            _ => dialog.keeping(),
                        };
                        self.dialog = Some((dialog, badge & !FOR_PORTAL));
                        self.list();
                        OK
                    }
                    OPEN => {
                        program.set_answer(Answer::Waiting);
                        self.home.prepare(START);
                        let name = program.name.clone();
                        let dialog = if words[0] & IS_PATH != 0 {
                            let start = place(&mut self.home, &program.suggestion);
                            Dialog::to_open_named(name, &program.suggestion, start)
                        } else if words[0] & DIRECTORY != 0 {
                            Dialog::to_open_directory(name, &self.last)
                        } else {
                            Dialog::to_open(name, &self.last)
                        };
                        self.dialog = Some((dialog, badge & !FOR_PORTAL));
                        self.list();
                        OK
                    }
                    NAME => {
                        let name = program.picked_name(words[1]).as_bytes();
                        let start = name.len().min(words[0] as usize);
                        let end = name.len().min(start + SHORT);
                        reply = rt::picker::words(&name[start..end]);
                        OK
                    }
                    ANSWER => match core::mem::replace(&mut program.answer, Answer::Nothing) {
                        Answer::Nothing => REFUSED,
                        Answer::Waiting => {
                            program.answer = Answer::Waiting;
                            WAITING
                        }
                        Answer::Cancelled => CANCELLED,
                        Answer::File(grant) if badge & FOR_PORTAL != 0 => {
                            program.keep(grant);
                            reply[0] = program.number();
                            OK
                        }
                        Answer::File(grant) => {
                            made = Some(grant.0);
                            send = Some((grant.0, rights::SEND));
                            reply[0] = program.number();
                            OK
                        }
                    },
                    // The portal has no files.
                    TAKE if badge & FOR_PORTAL == 0 => {
                        made = program.take(words[0]).map(|grant| grant.0);
                        send = made.map(|grant| (grant, rights::SEND));
                        if made.is_some() { OK } else { REFUSED }
                    }
                    // The portal drags nothing.
                    GIVE_PATH if badge & FOR_PORTAL == 0 && length <= SHORT => {
                        match program.hands.say(&bytes(words)[..length]) {
                            true => OK,
                            false => REFUSED,
                        }
                    }
                    GIVE if badge & FOR_PORTAL == 0 => {
                        let grant = unused.map(Endpoint);
                        match grant.and_then(|grant| take_given(&mut self.home, program, grant)) {
                            Some(given) => {
                                program.hands.give(given);
                                OK
                            }
                            None => REFUSED,
                        }
                    }
                    FINISH if badge & FOR_PORTAL == 0 => {
                        match self.dragged.add(&mut program.hands) {
                            Some(key) => {
                                reply = key;
                                OK
                            }
                            None => REFUSED,
                        }
                    }
                    RECEIVE if badge & FOR_PORTAL == 0 => match self.dragged.take(words) {
                        Some(files) => {
                            reply[0] = files.len() as u64;
                            program.hands.receive(files);
                            OK
                        }
                        None => REFUSED,
                    },
                    NEXT_PATH if badge & FOR_PORTAL == 0 => {
                        let part = program.hands.next_path(words[0] as usize);
                        reply = rt::picker::words(part);
                        OK
                    }
                    NEXT if badge & FOR_PORTAL == 0 => match program.hands.next() {
                        Some(mut given) => {
                            if let Some((number, path)) = given.picked.take() {
                                program.also_remember(number, path);
                            }
                            let grant = match program.only_reads {
                                true => given.read.take(),
                                false => given.all.take(),
                            };
                            made = grant.map(|grant| grant.0);
                            send = made.map(|grant| (grant, rights::SEND));
                            OK
                        }
                        None => REFUSED,
                    },
                    FORGET => {
                        program.forget();
                        self.dialog
                            .take_if(|(_, whose)| *whose == badge & !FOR_PORTAL);
                        OK
                    }
                    _ => REFUSED,
                },
            },
        };
        let answer = Message {
            label,
            words: reply,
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
        self.drop_dead();
    }

    /// Forgets the programs that ended, and closes the window if it was for one of them.
    fn drop_dead(&mut self) {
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
        let old = match (replace, dialog.keeps()) {
            (false, _) => Old::Refuse,
            (true, false) => Old::Empty,
            (true, true) => Old::Keep,
        };
        let result = self.grant(path.clone(), old);
        let Some((dialog, _)) = &mut self.dialog else {
            return;
        };
        match result {
            Ok(()) => {}
            Err(Failure::NotFound) if dialog.opens() && !dialog.wants_directory() => {
                dialog.say("There is no file with this name.");
            }
            Err(Failure::Exists | Failure::IsDirectory) if self.home.is_directory(&path) => {
                dialog.say("There is a directory with this name.");
            }
            Err(Failure::Exists) => dialog.ask_to_replace(),
            Err(why) => dialog.say(reason(why)),
        }
    }

    fn show_in(&self, desktop: &mut Desktop, home: &str) -> Result<(), Error> {
        match &self.dialog {
            Some((dialog, _)) => desktop.show(|number| show(dialog, home, number)),
            None => Ok(()),
        }
    }

    /// Takes the path that the user picked in the desktop's window. That asked already whether
    /// to replace a file.
    fn finish(&mut self, path: String) -> Result<(), Failure> {
        let keeps = matches!(&self.dialog, Some((dialog, _)) if dialog.keeps());
        self.grant(path, if keeps { Old::Keep } else { Old::Empty })
    }

    /// Closes the window, and gives the program this file.
    fn grant(&mut self, path: String, old: Old) -> Result<(), Failure> {
        let Some((dialog, whose)) = &self.dialog else {
            return Ok(());
        };
        let opens = dialog.opens();
        let is_directory = dialog.wants_directory();
        // `close` finds out if it's gone.
        let program = self.programs.find(*whose);
        let and_read = program.as_ref().is_some_and(|program| program.and_read);
        let only_reads = program.as_ref().is_some_and(|program| program.only_reads);
        let grant = match opens {
            // What belongs to other programs isn't for this one.
            _ if is_directory => {
                let first = path.split('/').next().unwrap_or("");
                if is_private(first.as_bytes()) {
                    return Err(Failure::NotAllowed);
                }
                self.home.open_directory(&path, only_reads)
            }
            true => self.home.open_file(&path, only_reads),
            false => self.home.make_file(&path, old, and_read),
        }?;
        if opens || and_read {
            self.last = match is_directory {
                true => path.clone(),
                false => directory_of(path.as_bytes()).into(),
            };
        }
        if let Some(program) = program {
            program.remember(path);
        }
        self.close(Answer::File(grant));
        Ok(())
    }
}

/// Checks a file that a program gives for another one, under the path that it said before.
fn take_given(home: &mut Home, program: &mut Program, grant: Endpoint) -> Option<Given> {
    let path = program.hands.path();
    if !program.hands.has_room() {
        return None;
    }
    let number = picked_number(&path);
    let picked = match number {
        Some(number) => Some((number, String::from(program.picked_path(number)?))),
        None => None,
    };
    let real = match &picked {
        Some((_, real)) => real,
        None => {
            let path = str::from_utf8(&path).ok()?;
            path.strip_prefix(variable("HOME")?)?.strip_prefix('/')?
        }
    };
    let (all, read) = drops::check(home, grant, real).ok()?;
    Some(Given {
        path,
        picked,
        all: Some(all),
        read: Some(read),
    })
}

/// Where the window starts for a path that someone typed.
fn place<'a>(home: &mut Home, path: &'a [u8]) -> &'a str {
    let directory = directory_of(path);
    match home.is_directory(directory) {
        true => directory,
        false => "",
    }
}

fn reason(why: Failure) -> &'static str {
    match why {
        Failure::NotFound | Failure::NotDirectory => "This directory is gone.",
        Failure::IsDirectory => "This is a directory.",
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
            (Some((dialog, _)), 0) => dialog.question(),
            (Some((dialog, _)), 1) if dialog.is_at_top() => "~".into(),
            (Some((dialog, _)), 1) => format!("~/{}", dialog.directory()),
            (Some((dialog, _)), 2) => dialog.name.text().into(),
            (Some((dialog, _)), 4) => match (dialog.asks_to_replace(), dialog.keeps()) {
                _ if dialog.opens() => "Open".into(),
                (false, _) => "Save".into(),
                (true, false) => "Replace".into(),
                (true, true) => "Change".into(),
            },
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
extern "C" fn picker_opens() -> bool {
    with_dialog(|dialog| dialog.opens())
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
