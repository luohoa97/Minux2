//! Weston 16.0.2, the compositor that Wayland's own developers write. It can take the
//! place of Easton. Its code is in `source/`, unchanged, and `LICENSE` has its license.
//!
//! This half sets it up, and gives it the screen. `backend.c` connects both to it.
//! Programs reach it through [`minux_libc::connections`], and what it would load from
//! files is built in, see [`MODULES`].
//!
//! If init handed it the graphics card, and that has 3D commands, the card draws. See
//! `card.c`. Otherwise the CPU does, as Pixman.
//!
//! The argument has four badges, of 16 bits each. The lowest is the one of the input driver.
//! Nobody else can say that a key was pressed. The next is the one of the program that asks
//! the user about permissions, see `prompt.c`. Then come those of the programs for the panel
//! and the background, see `panel.c`, and for the login screen. That one takes the panel's
//! place, because only that program can say when the first picture should appear.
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
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};
use easton_core::cursor;
use libwayland as _;
use mesa as _;
use minux_libc::{
    connections, gpu,
    modules::{self, Symbol},
    stack,
};
use pixman as _;
use rt::{
    Endpoint, Log,
    gpu::{Area, News, Screen},
    pool::Account,
    service::EXTRAS,
    shell, start,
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
/// The driver for the screen. The pool comes before it.
const SCREEN_DRIVER: Endpoint = Endpoint(EXTRAS + 6);

/// Mesa needs that much to translate shaders.
const MESA_STACK: usize = 4 << 20;

/// Where pictures for the screen are. Nothing else here uses addresses from here on.
const PICTURES: u64 = 0x50_0000_0000;

unsafe extern "C" {
    fn wet_main(count: c_int, arguments: *mut *mut c_char, test: *const c_void) -> c_int;
    fn minux_backend_init(compositor: *mut c_void, config: *mut c_void) -> c_int;
    static gl_renderer_interface: c_void;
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
    // Only `card.c` asks for this.
    Symbol {
        module: "gl-renderer.so",
        name: "gl_renderer_interface",
        address: &raw const gl_renderer_interface,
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
    let driver = argument & 0xffff;
    PROMPT.store(argument >> 16 & 0xffff, Relaxed);
    // Never at the same time.
    let desktop = [argument >> 32 & 0xffff, argument >> 48];
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(SPACE, MEMORY, print) }?;
    let pool = Account(start::capability(shell::POOL)?);
    // SAFETY: nothing else uses these addresses.
    let screen = unsafe { Screen::open(SCREEN_DRIVER, SPACE, MEMORY, pool, PICTURES) }?;
    let (width, height) = screen.size();
    SCREEN.0.replace(Some(screen));
    connections::allow(ENDPOINT, driver, desktop)?;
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
    let width = format!("--width={width}");
    let height = format!("--height={height}");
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
    let mut run = || unsafe { wet_main(count, pointers.as_mut_ptr(), null()) };
    if start::capability(shell::GPU).is_err() {
        return Ok(run());
    }
    stack::run(MESA_STACK, run).ok_or(Error::OutOfMemory)
}

/// A value that only the program's one thread uses.
struct Shared<T>(RefCell<T>);

// SAFETY: there is only one thread.
unsafe impl<T> Sync for Shared<T> {}

static SCREEN: Shared<Option<Screen>> = Shared(RefCell::new(None));

/// Copies a part of a frame to the picture for the screen, with the cursor on top.
///
/// # Safety
/// `frame` must have rows of `width` pixels, up to `bottom`.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_copy(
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
    let mut screen = SCREEN.0.borrow_mut();
    let Some(screen) = &mut *screen else {
        return;
    };
    for y in top..bottom {
        // SAFETY: the caller guarantees that the row is there.
        let row = unsafe {
            core::slice::from_raw_parts(frame.add(y as usize * width as usize), width as usize)
        };
        let part = &row[left as usize..right as usize];
        screen.write(left as usize, y as usize, part);
        if !has_cursor || !(cursor_y..cursor_y + cursor::HEIGHT).contains(&y) {
            continue;
        }
        for x in left.max(cursor_x)..right.min(cursor_x + cursor::WIDTH) {
            if let Some(color) = cursor::pixel(x - cursor_x, y - cursor_y) {
                screen.write(x as usize, y as usize, &[color]);
            }
        }
    }
}

/// Shows what changed in the picture. Returns whether that worked.
///
/// # Safety
/// There must be `count` boxes.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_show(boxes: *const [i32; 4], count: c_int) -> bool {
    // SAFETY: as the caller says.
    let boxes = unsafe { core::slice::from_raw_parts(boxes, count as usize) };
    let areas = boxes.iter().map(|area| {
        // They are in the picture, so they fit.
        let [left, top, right, bottom] = area.map(|n| n as u16);
        Area {
            left,
            top,
            right,
            bottom,
        }
    });
    let mut screen = SCREEN.0.borrow_mut();
    screen.as_mut().is_some_and(|screen| screen.draw(areas))
}

/// Looks for news about the screen. Returns 1 if the driver needs a new picture, and 2 if it
/// should also have the size that this writes to `size`.
#[unsafe(no_mangle)]
extern "C" fn minux_look(size: &mut [c_int; 2]) -> c_int {
    let mut screen = SCREEN.0.borrow_mut();
    match screen.as_mut().map_or(News::Nothing, Screen::look) {
        News::Nothing => 0,
        News::Lost => 1,
        News::Size(width, height) => {
            *size = [width as c_int, height as c_int];
            2
        }
    }
}

/// Makes a new picture, all black. If that fails, the old one stays.
#[unsafe(no_mangle)]
extern "C" fn minux_replace(width: c_int, height: c_int) -> bool {
    let mut screen = SCREEN.0.borrow_mut();
    let result = screen
        .as_mut()
        .map(|screen| screen.replace(width as u32, height as u32));
    matches!(result, Some(Ok(())))
}

/// Hands a picture on the card to the driver of the screen. Returns its number there, or 0.
#[unsafe(no_mangle)]
extern "C" fn minux_take(file: c_int) -> u32 {
    let screen = SCREEN.0.borrow();
    let number = screen
        .as_ref()
        .and_then(|screen| gpu::with_picture(file, |picture| screen.take(picture).ok())?);
    number.unwrap_or(0)
}

/// Shows such a picture, or what changed in it. Returns whether that worked.
#[unsafe(no_mangle)]
extern "C" fn minux_show_picture(
    number: u32,
    width: c_int,
    height: c_int,
    changed: &[i32; 4],
) -> bool {
    // They are in the picture, so they fit.
    let [left, top, right, bottom] = changed.map(|n| n as u16);
    let changed = Area {
        left,
        top,
        right,
        bottom,
    };
    let mut screen = SCREEN.0.borrow_mut();
    let size = (width as u32, height as u32);
    screen
        .as_mut()
        .is_some_and(|screen| screen.show(number, size, changed))
}

/// Weston is done with such a picture.
#[unsafe(no_mangle)]
extern "C" fn minux_forget_picture(number: u32) {
    if let Some(screen) = &*SCREEN.0.borrow() {
        screen.forget(number);
    }
}

/// The colors of the cursor, with 0 where there is none, and opaque elsewhere.
#[unsafe(no_mangle)]
extern "C" fn minux_cursor(pixels: &mut [u32; (cursor::WIDTH * cursor::HEIGHT) as usize]) {
    let places = (0..cursor::HEIGHT).flat_map(|y| (0..cursor::WIDTH).map(move |x| (x, y)));
    for (pixel, (x, y)) in pixels.iter_mut().zip(places) {
        *pixel = cursor::pixel(x, y).map_or(0, |color| 0xff << 24 | color);
    }
}

/// See [`connections::expect`].
#[unsafe(no_mangle)]
extern "C" fn minux_expect_panel() -> c_int {
    connections::expect()
}

/// The badge of the program that may ask the user, or 0.
static PROMPT: AtomicU64 = AtomicU64::new(0);

/// See `prompt.c`.
#[unsafe(no_mangle)]
extern "C" fn minux_may_prompt(socket: c_int) -> bool {
    let prompt = PROMPT.load(Relaxed);
    prompt != 0 && connections::caller(socket) == Some(prompt)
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
