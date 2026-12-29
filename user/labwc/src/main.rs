//! labwc 0.20.3, a compositor for Wayland that LXQt can run on. Its code is in `source/`,
//! unchanged, and `LICENSE` has its license. wlroots does most of the work.
//!
//! This half sets it up, and gives it the screen. Programs reach it through
//! [`libc_shim::connections`]. `glue.c` decides what each of them may ask for.
//!
//! The lower half of the argument is the badge of the input driver. Nobody else can say
//! that a key was pressed. The upper half is the badge of the only program that may place
//! panels, see and control the windows of others, or take screenshots. If it's 0, nobody can.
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
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};
use glib as _;
use libc_shim::{connections, files, vfork::use_starter};
use libpng as _;
use libwayland as _;
use libxml2 as _;
use pixman as _;
use rt::{Endpoint, Log, Notification, service::EXTRAS};

rt::entry!(main);

/// What init's service list grants.
const SCREEN: u64 = EXTRAS;
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 3;
const FLIP_PORTS: u64 = EXTRAS + 4;
const LOG: Log = Log(EXTRAS + 5);
/// The directory with the settings, only to read.
const SETTINGS: Endpoint = Endpoint(EXTRAS + 6);
/// Asks init for another terminal, and can't do anything else.
const TERMINAL: Notification = Notification(EXTRAS + 7);
/// The fonts, and which of them to use for what, both only to read.
const FONTS: Endpoint = Endpoint(EXTRAS + 8);
const FONT_SETTINGS: Endpoint = Endpoint(EXTRAS + 9);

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
    let (driver, trusted) = (argument & 0xffff_ffff, argument >> 32);
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { libc_shim::init(SPACE, MEMORY, print) }?;
    wlroots::open_screen(SCREEN, SPACE, MEMORY, FLIP_PORTS)?;
    connections::allow(ENDPOINT, driver, None)?;
    TRUSTED.store(trusted, Relaxed);
    // Without it, there are labwc's own settings.
    let _ = files::mount("/etc/xdg/labwc", SETTINGS);
    let _ = files::mount("/usr/share/fonts", FONTS);
    let _ = files::mount("/etc/fonts", FONT_SETTINGS);
    xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;
    use_starter(start);
    let mut name = *b"labwc\0";
    let mut arguments = [name.as_mut_ptr().cast(), null_mut()];
    // SAFETY: the argument is a C string, with a null after it, and both stay until this
    // returns.
    Ok(unsafe { labwc_main(1, arguments.as_mut_ptr()) })
}

/// Runs when the settings say that a key or a menu starts a program.
fn start(path: &str) -> bool {
    path.ends_with("/weston-terminal") && TERMINAL.notify().is_ok()
}

/// The badge of the program that may do more than others, or 0.
static TRUSTED: AtomicU64 = AtomicU64::new(0);

/// See `glue.c`.
#[unsafe(no_mangle)]
extern "C" fn minux_is_trusted(socket: c_int) -> bool {
    connections::caller(socket).is_some_and(|badge| badge == TRUSTED.load(Relaxed))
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
