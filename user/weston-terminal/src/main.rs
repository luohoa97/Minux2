//! Weston's terminal: `weston-terminal`, one of the programs that come with Weston
//! 16.0.2. Its code is in `user/weston/source/`, unchanged, and uses Cairo and Weston's
//! own small toolkit.
//!
//! It asks `forkpty` for a shell, but init starts that one, see `minux_libc::pty`. For the
//! shell this is a terminal like `user/terminal`, and it can't tell the difference.

#![no_std]
#![no_main]

use abi::Error;
use cairo as _;
use core::ffi::{c_char, c_int};
use libwayland as _;
use minux_libc::{compositor::use_compositor, files, pty::use_console};
use pixman as _;
use rt::{
    Endpoint, Log,
    names::look_up,
    service::{self, CALLS, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
const OWN_ENDPOINT: u64 = EXTRAS + 2;
const LOG: Log = Log(EXTRAS + 3);
/// The directory with the settings, only to read.
const SETTINGS: Endpoint = Endpoint(EXTRAS + 4);
/// The directories with the fonts and with their settings, only to read.
const FONTS: Endpoint = Endpoint(EXTRAS + 5);
const FONT_SETTINGS: Endpoint = Endpoint(EXTRAS + 6);

unsafe extern "C" {
    fn minux_set_colors();
    fn terminal_main(count: c_int, arguments: *mut *mut c_char) -> c_int;
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(code) => code as u64,
        Err(error) => {
            let _ = LOG.line(format_args!("can't start: {error:?}"));
            1
        }
    }
}

fn run() -> Result<i32, Error> {
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(SPACE, MEMORY, print) }?;
    use_compositor(look_up("compositor").map_err(|_| Error::BadArgument)?);
    use_console(CALLS, OWN_ENDPOINT);
    for (path, contents) in weston_toolkit::FILES {
        files::add(path, contents).map_err(|_| Error::OutOfMemory)?;
    }
    // SAFETY: it's ready, and there is one thread. Weston itself says if they are bad.
    unsafe { weston_settings::find(SETTINGS) }.map_err(|_| Error::OutOfMemory)?;
    fontconfig::use_fonts(FONTS, FONT_SETTINGS);
    xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;
    service::ready()?;
    let mut name = *b"weston-terminal\0";
    let mut arguments = [name.as_mut_ptr().cast(), core::ptr::null_mut()];
    // SAFETY: the argument is a C string, with a null after it, and both stay until
    // this returns. Nothing uses the colors before.
    Ok(unsafe {
        minux_set_colors();
        terminal_main(1, arguments.as_mut_ptr())
    })
}

/// Logs text without the end of its line.
fn print(text: &[u8]) {
    for line in text.split(|byte| *byte == b'\n') {
        // The theme has no pointers for dragging things to other programs.
        if line.is_empty() || line.starts_with(b"could not load cursor") {
            continue;
        }
        let text = str::from_utf8(line).unwrap_or("not UTF-8");
        let _ = LOG.line(format_args!("{text}"));
    }
}
