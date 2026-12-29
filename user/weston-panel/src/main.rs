//! The panel and the background of Weston's desktop: `weston-desktop-shell`, one of the
//! programs that come with Weston 16.0.2. Its code is in `user/weston/source/`,
//! unchanged, and uses Cairo and Weston's own small toolkit.
//!
//! It's a program like any other. Only that Weston knows its badge from init lets it
//! place the panel and the background, see `user/weston/src/panel.c`.
//!
//! `config/generated/` has what `wayland-scanner` 1.26.0 makes from Weston's protocol for
//! this, with `client-header`.

#![no_std]
#![no_main]

use abi::Error;
use cairo as _;
use core::ffi::{c_char, c_int};
use libwayland as _;
use minux_libc::{compositor::use_compositor, files, vfork::use_starter};
use pixman as _;
use rt::{
    Endpoint, Log, Notification, launcher,
    names::look_up,
    service::{self, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
const LOG: Log = Log(EXTRAS + 2);
/// The directories with the settings and with pictures for the background, only to read.
const SETTINGS: Endpoint = Endpoint(EXTRAS + 3);
const BACKGROUNDS: Endpoint = Endpoint(EXTRAS + 4);
/// Asks init for another terminal, and can't do anything else.
const TERMINAL: Notification = Notification(EXTRAS + 5);
/// The directories with the fonts and with their settings, only to read.
const FONTS: Endpoint = Endpoint(EXTRAS + 6);
const FONT_SETTINGS: Endpoint = Endpoint(EXTRAS + 7);
/// Asks init for the second program, where there is no launcher.
const BROWSER: Notification = Notification(EXTRAS + 8);

unsafe extern "C" {
    fn desktop_shell_main(count: c_int, arguments: *mut *mut c_char) -> c_int;
}

/// Files that it reads, only in the memory of this program.
const FILES: &[(&str, &[u8])] = &[
    (
        "/usr/share/weston/pattern.png",
        include_bytes!("../../weston/source/data/pattern.png"),
    ),
    (
        "/usr/share/weston/icon_terminal.png",
        include_bytes!("../../weston/source/data/icon_terminal.png"),
    ),
    (
        "/usr/share/weston/icon_netsurf.png",
        include_bytes!("../icon_netsurf.png"),
    ),
    (
        "/usr/share/weston/icon_leave.png",
        include_bytes!("../icon_leave.png"),
    ),
];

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
    for (path, contents) in FILES.iter().chain(weston_toolkit::FILES) {
        files::add(path, contents).map_err(|_| Error::OutOfMemory)?;
    }
    // SAFETY: it's ready, and there is one thread. Weston itself says if they are bad.
    unsafe { weston_settings::find(SETTINGS) }.map_err(|_| Error::OutOfMemory)?;
    // Without it, the background is a pattern or a color.
    let _ = files::mount("/usr/share/backgrounds", BACKGROUNDS);
    fontconfig::use_fonts(FONTS, FONT_SETTINGS);
    xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;
    use_starter(start);
    let mut name = *b"weston-desktop-shell\0";
    let mut arguments = [name.as_mut_ptr().cast(), core::ptr::null_mut()];
    // SAFETY: the argument is a C string, with a null after it, and both stay until
    // this returns.
    Ok(unsafe { desktop_shell_main(1, arguments.as_mut_ptr()) })
}

/// The panel and the background are on the screen.
#[unsafe(no_mangle)]
extern "C" fn minux_panel_is_ready() {
    // It can only fail without init, and then nobody waits.
    let _ = service::ready();
}

/// Runs when someone clicks a button. The settings say which program it's for. The launcher
/// starts all but the terminal, if init says that there is one.
fn start(path: &str) -> bool {
    if path != "/usr/bin/weston-terminal"
        && let Some(name) = path.strip_prefix("/usr/bin/")
        && let Ok(launcher) = look_up("launcher")
    {
        return launcher::open(launcher, name) == Ok(launcher::Answer::Started);
    }
    let opener = match path {
        "/usr/bin/weston-terminal" => TERMINAL,
        "/usr/bin/netsurf" => BROWSER,
        _ => return false,
    };
    opener.notify().is_ok()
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
