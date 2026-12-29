//! Weston 16.0.2, the compositor that Wayland's own developers write. It can take the
//! place of Easton. Its code is in `source/`, unchanged, and `LICENSE` has its license.
//!
//! This half sets it up, and gives it the screen. `backend.c` connects both to it.
//! Programs reach it through [`minux_libc::connections`], and what it would load from
//! files is built in, see [`MODULES`].
//!
//! The lower half of the argument is the badge of the input driver. Nobody else can say
//! that a key was pressed. The upper half is the badge of the program for the panel and
//! the background, see `panel.c`.
//!
//! `config/generated/` has what `wayland-scanner` 1.26.0 makes from the protocols of
//! Weston and of wayland-protocols 1.47, with `server-header` and `private-code`.
//! `other/` has headers for the few names that Weston uses from libraries for Linux.

#![no_std]
#![no_main]

extern crate alloc;

use abi::Error;
use alloc::{ffi::CString, format, vec::Vec};
use core::{
    cell::RefCell,
    ffi::{c_char, c_int, c_void},
    ptr::{null, null_mut},
};
use easton_core::cursor;
use libwayland as _;
use minux_libc::{
    connections,
    modules::{self, Symbol},
};
use pixman as _;
use rt::{
    Endpoint, Log,
    object::screen,
    screen::{Flipper, Pixels},
    service::EXTRAS,
};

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

const PICTURES: u64 = 2;

unsafe extern "C" {
    fn wet_main(count: c_int, arguments: *mut *mut c_char, test: *const c_void) -> c_int;
    fn minux_backend_init(compositor: *mut c_void, config: *mut c_void) -> c_int;
    fn wet_shell_init(
        compositor: *mut c_void,
        count: *mut c_int,
        arguments: *mut *mut c_char,
    ) -> c_int;
}

/// What Weston loads by name. It only knows its own backends, and the headless one has
/// just the settings that this one needs.
static MODULES: &[Symbol] = &[
    Symbol {
        module: "headless-backend.so",
        name: "weston_backend_init",
        address: minux_backend_init as *const c_void,
    },
    Symbol {
        module: "desktop-shell.so",
        name: "wet_shell_init",
        address: wet_shell_init as *const c_void,
    },
];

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
    let (driver, panel) = (argument & 0xffff_ffff, argument >> 32);
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(SPACE, MEMORY, print) }?;
    let size = screen(SCREEN)?;
    let pixels = Pixels::map_pictures(SCREEN, SPACE, MEMORY, PICTURES)?;
    let flipper = Flipper::new(FLIP_PORTS, &pixels)?;
    DISPLAY.0.replace(Some((pixels, flipper)));
    connections::allow(ENDPOINT, driver, Some(panel))?;
    modules::set(MODULES);
    // SAFETY: it's ready, and there is one thread.
    let settings = unsafe { weston_settings::find(SETTINGS) };
    let (settings, from_system) = settings.map_err(|_| Error::OutOfMemory)?;
    if !from_system {
        LOG.line(format_args!(
            "/etc/xdg/weston/weston.ini is missing or makes no sense, so here are the first settings"
        ))?;
    }
    xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;

    let config = format!("--config={}", settings.to_str().unwrap_or_default());
    let width = format!("--width={}", size.width);
    let height = format!("--height={}", size.height);
    let arguments = [
        "weston",
        "--backend=headless",
        "--renderer=pixman",
        "--shell=desktop",
        &config,
        // Nothing could turn the screen off.
        "--idle-time=0",
        &width,
        &height,
    ];
    let arguments = arguments.map(|text| CString::new(text).expect("it has no zeros"));
    let mut pointers: Vec<_> = arguments.map(CString::into_raw).into();
    let count = pointers.len() as c_int;
    pointers.push(null_mut());
    // SAFETY: the arguments are C strings that stay forever, with a null at the end.
    Ok(unsafe { wet_main(count, pointers.as_mut_ptr(), null()) })
}

/// A value that only the program's one thread uses.
struct Shared<T>(RefCell<T>);

// SAFETY: there is only one thread.
unsafe impl<T> Sync for Shared<T> {}

static DISPLAY: Shared<Option<(Pixels, Flipper)>> = Shared(RefCell::new(None));

#[unsafe(no_mangle)]
extern "C" fn minux_pictures() -> c_int {
    let display = DISPLAY.0.borrow();
    display.as_ref().map_or(1, |(pixels, _)| pixels.pictures()) as c_int
}

/// Copies a part of a frame to one of the screen's pictures, with the cursor on top.
///
/// # Safety
/// `frame` must have rows of `width` pixels, up to `bottom`.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_copy(
    picture: c_int,
    frame: *const u32,
    width: c_int,
    left: c_int,
    top: c_int,
    right: c_int,
    bottom: c_int,
    has_cursor: bool,
    cursor_x: c_int,
    cursor_y: c_int,
) {
    let mut display = DISPLAY.0.borrow_mut();
    let Some((pixels, _)) = &mut *display else {
        return;
    };
    for y in top..bottom {
        // SAFETY: the caller guarantees that the row is there.
        let row = unsafe {
            core::slice::from_raw_parts(frame.add(y as usize * width as usize), width as usize)
        };
        let part = &row[left as usize..right as usize];
        pixels.write_to(picture as usize, left as usize, y as usize, part);
        if !has_cursor || !(cursor_y..cursor_y + cursor::HEIGHT).contains(&y) {
            continue;
        }
        for x in left.max(cursor_x)..right.min(cursor_x + cursor::WIDTH) {
            if let Some(color) = cursor::pixel(x - cursor_x, y - cursor_y) {
                pixels.write_to(picture as usize, x as usize, y as usize, &[color]);
            }
        }
    }
}

#[unsafe(no_mangle)]
extern "C" fn minux_show(picture: c_int) {
    if let Some((_, flipper)) = &mut *DISPLAY.0.borrow_mut() {
        // It has the ports, so nothing can go wrong.
        let _ = flipper.show(picture as usize);
    }
}

/// See [`connections::expect`].
#[unsafe(no_mangle)]
extern "C" fn minux_expect_panel() -> c_int {
    connections::expect()
}

/// Text for the log that isn't a whole line yet.
static LINE: Shared<Vec<u8>> = Shared(RefCell::new(Vec::new()));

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
