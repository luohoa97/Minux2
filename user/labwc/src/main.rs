//! labwc 0.20.3, a compositor for Wayland that LXQt can run on. Its code is in `source/`,
//! unchanged, and `LICENSE` has its license. wlroots does most of the work.
//!
//! This half sets it up, and gives it the screen. Programs reach it through
//! [`minux_libc::connections`]. `glue.c` decides what each of them may ask for.
//!
//! The lowest 16 bits of the argument are the badge of the input driver. Nobody else can say
//! that a key was pressed. The next 16 are the one of the program that asks the user about
//! permissions, see `prompt.c`. Each byte of the upper half can name a program that may do more
//! than others: its badge is in the lower five bits, and its rights, as in `glue.c`, are in
//! the three above.
//!
//! labwc is under the GPL, version 2 only, so nothing under the GPL 3 or only under the
//! Apache License may be built into it.

#![no_std]
#![no_main]

extern crate alloc;

use abi::Error;
use alloc::vec::Vec;
use cairo as _;
use core::{
    cell::RefCell,
    ffi::{c_char, c_int},
    ptr::null_mut,
    sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
};
use glib as _;
use libdrm as _;
use libpng as _;
use libwayland as _;
use libxml2 as _;
use mesa as _;
use minux_libc::{connections, files, stack, vfork::use_starter};
use pango as _;
use pixman as _;
use rt::{
    Endpoint, Log, Notification,
    launcher::{self, Answer},
    service::EXTRAS,
    shell,
    start::{self, variable},
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 2;
const LOG: Log = Log(EXTRAS + 3);
/// The directory with the settings, only to read.
const SETTINGS: Endpoint = Endpoint(EXTRAS + 4);
/// The fonts, and which of them to use for what, both only to read.
const FONTS: Endpoint = Endpoint(EXTRAS + 5);
const FONT_SETTINGS: Endpoint = Endpoint(EXTRAS + 6);
/// The driver for the screen. The pool comes before it.
const SCREEN_DRIVER: Endpoint = Endpoint(EXTRAS + 8);
/// Asks init for another terminal, and can't do anything else. It's there if `TERMINAL` says
/// which program that is.
const TERMINAL: Notification = Notification(EXTRAS + 10);
/// Starts any program that has a window, and has that place without a `TERMINAL`.
const LAUNCHER: Endpoint = Endpoint(EXTRAS + 10);

unsafe extern "C" {
    fn labwc_main(count: c_int, arguments: *mut *mut c_char) -> c_int;
}

fn main(argument: usize) -> u64 {
    match run(argument as u64) {
        Ok(code) => code as u64,
        Err(error) => {
            let _ = LOG.line(format_args!("can't start: {error:?}"));
            1
        }
    }
}

fn run(argument: u64) -> Result<i32, Error> {
    let (driver, rights) = (argument & 0xffff, (argument >> 32) as u32);
    PROMPT.store(argument >> 16 & 0xffff, Relaxed);
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(SPACE, MEMORY, print) }?;
    wlroots::open_screen(SCREEN_DRIVER, SPACE, MEMORY)?;
    connections::allow(ENDPOINT, driver, [0; 2])?;
    RIGHTS.store(rights, Relaxed);
    // Without it, there are labwc's own settings.
    let _ = files::mount("/etc/xdg/labwc", SETTINGS);
    fontconfig::use_fonts(FONTS, FONT_SETTINGS);
    xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;
    use_starter(start);
    let mut name = *b"labwc\0";
    let mut arguments = [name.as_mut_ptr().cast(), null_mut()];
    // SAFETY: the argument is a C string, with a null after it, and both stay until this
    // returns.
    let mut run = || unsafe { labwc_main(1, arguments.as_mut_ptr()) };
    if start::capability(shell::GPU).is_err() {
        return Ok(run());
    }
    stack::run(wlroots::STACK, run).ok_or(Error::OutOfMemory)
}

/// Runs when the settings say that a key or a menu starts a program.
fn start(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    match variable("TERMINAL") {
        Some(terminal) => name == terminal && TERMINAL.notify().is_ok(),
        None => launcher::open(LAUNCHER, name) == Ok(Answer::Started),
    }
}

/// Who may do more than others, as in the argument.
static RIGHTS: AtomicU32 = AtomicU32::new(0);

/// See `glue.c`.
#[unsafe(no_mangle)]
extern "C" fn minux_rights(socket: c_int) -> u32 {
    let Some(badge) = connections::caller(socket).filter(|badge| *badge != 0) else {
        return 0;
    };
    let programs = RIGHTS.load(Relaxed).to_le_bytes();
    programs
        .iter()
        .filter(|program| u64::from(**program & 0x1f) == badge)
        .fold(0, |rights, program| rights | u32::from(program >> 5))
}

/// The badge of the program that may ask the user, or 0.
static PROMPT: AtomicU64 = AtomicU64::new(0);

/// See `prompt.c`.
#[unsafe(no_mangle)]
extern "C" fn minux_may_prompt(socket: c_int) -> bool {
    let prompt = PROMPT.load(Relaxed);
    prompt != 0 && connections::caller(socket) == Some(prompt)
}

struct Line(RefCell<Vec<u8>>);

// SAFETY: there is only one thread.
unsafe impl Sync for Line {}

/// Text for the log that isn't a whole line yet.
static LINE: Line = Line(RefCell::new(Vec::new()));

/// Logs whole lines.
fn print(text: &[u8]) {
    let mut line = LINE.0.borrow_mut();
    line.extend_from_slice(text);
    while let Some(end) = line.iter().position(|byte| *byte == b'\n') {
        let text = str::from_utf8(&line[..end]).unwrap_or("not UTF-8");
        let _ = LOG.line(format_args!("{text}"));
        line.drain(..=end);
    }
}
