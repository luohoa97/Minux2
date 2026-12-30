//! The login screen. Init shows it while nobody is logged in, and ends it when someone is.
//!
//! It asks the service for accounts who there is, and whether a password is right. It knows
//! no passwords itself, and has no files but fonts. Nobody else can show a window before
//! someone is logged in, so what is on the screen then is always this.
//!
//! On Weston it also takes the place of the program for the panel, which only runs for a user.

#![no_std]
#![no_main]

extern crate alloc;

use abi::Error;
use alloc::{ffi::CString, vec::Vec};
use cairo as _;
use core::{
    cell::RefCell,
    ffi::{CStr, c_char, c_int},
};
use libwayland as _;
use minux_libc::{compositor::use_compositor, files};
use pixman as _;
use rt::{
    Endpoint, Log,
    accounts::{Accounts, Answer, LOST_HOME, Listed, flags},
    names::look_up,
    service::{self, EXTRAS},
    services::{POWER_OFF, power},
    shell::{ACCOUNTS, MEMORY, POWER, SPACE},
    start::capability,
};

rt::entry!(main);

/// What init's service list grants first. It finds others by name.
const LOG: Log = Log(EXTRAS);
/// The directories with the fonts and with their settings, only to read.
const FONTS: Endpoint = Endpoint(EXTRAS + 1);
const FONT_SETTINGS: Endpoint = Endpoint(EXTRAS + 2);

struct Screen {
    accounts: Accounts,
    users: Vec<Listed>,
    /// What C code reads.
    name: CString,
}

/// Only for the functions that C code calls, which can't get at anything else.
struct Shared(RefCell<Option<Screen>>);

// SAFETY: this program has one thread.
unsafe impl Sync for Shared {}

static SCREEN: Shared = Shared(RefCell::new(None));

fn with<R>(f: impl FnOnce(&mut Screen) -> R) -> R {
    let mut screen = SCREEN.0.borrow_mut();
    f(screen.as_mut().expect("it's there before the window"))
}

unsafe extern "C" {
    fn login_show();
}

fn main(_: usize) -> u64 {
    if let Err(error) = run() {
        let _ = LOG.line(format_args!("login: {error:?}"));
    }
    // Init starts it again.
    1
}

fn run() -> Result<(), Error> {
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(capability(SPACE)?, capability(MEMORY)?, print) }?;
    use_compositor(look_up("compositor").map_err(|_| Error::BadArgument)?);
    for (path, contents) in weston_toolkit::FILES {
        files::add(path, contents).map_err(|_| Error::OutOfMemory)?;
    }
    fontconfig::use_fonts(FONTS, FONT_SETTINGS);
    xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;
    let accounts = Accounts(Endpoint(capability(ACCOUNTS)?));
    *SCREEN.0.borrow_mut() = Some(Screen {
        accounts,
        users: accounts.list().collect(),
        name: CString::default(),
    });
    // SAFETY: all that it needs is there, and this runs once.
    unsafe { login_show() };
    Err(Error::Disconnected)
}

// What `login.h` describes.

#[unsafe(no_mangle)]
extern "C" fn login_users() -> c_int {
    with(|screen| screen.users.len() as c_int)
}

#[unsafe(no_mangle)]
extern "C" fn login_name(user: c_int) -> *const c_char {
    with(|screen| {
        let name = screen.users.get(user as usize);
        let name = name.map_or("", |listed| listed.user.name.as_str());
        // A name has no zeros.
        screen.name = CString::new(name).unwrap_or_default();
        screen.name.as_ptr()
    })
}

#[unsafe(no_mangle)]
extern "C" fn login_has_password(user: c_int) -> bool {
    with(|screen| {
        let user = screen.users.get(user as usize);
        user.is_some_and(|listed| listed.flags & flags::HAS_PASSWORD != 0)
    })
}

/// # Safety
/// `password` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn login_check(user: c_int, password: *const c_char) -> c_int {
    // SAFETY: the caller guarantees it.
    let password = unsafe { CStr::from_ptr(password) }.to_bytes();
    with(|screen| {
        let Some(listed) = screen.users.get(user as usize) else {
            return 2;
        };
        match screen.accounts.check(listed.user.name, password) {
            Ok(Answer::Done) => 0,
            Ok(Answer::WrongPassword) => 1,
            Ok(Answer::TooOften) => 3,
            Ok(Answer::NeedsRecovery) => 4,
            _ => 2,
        }
    })
}

#[unsafe(no_mangle)]
extern "C" fn login_wait(user: c_int) -> c_int {
    with(|screen| {
        let listed = screen.users.get(user as usize);
        let seconds = listed.and_then(|listed| screen.accounts.wait(listed.user.name).ok());
        seconds.unwrap_or(0).try_into().unwrap_or(c_int::MAX)
    })
}

#[unsafe(no_mangle)]
extern "C" fn login_lost_home() -> bool {
    rt::start::variable(LOST_HOME).is_some()
}

#[unsafe(no_mangle)]
extern "C" fn login_enter() {
    let answer = with(|screen| screen.accounts.enter());
    if answer != Ok(Answer::Done) {
        let _ = LOG.line(format_args!("login: can't log in: {answer:?}"));
        // Init starts this again, and the user can try once more.
        rt::exit(1);
    }
}

#[unsafe(no_mangle)]
extern "C" fn login_moves() -> c_int {
    let moves = with(|screen| screen.accounts.moves());
    let percent = moves.ok().flatten().map(c_int::try_from);
    percent.and_then(Result::ok).unwrap_or(-1)
}

#[unsafe(no_mangle)]
extern "C" fn login_turn_off() {
    if let Ok(init) = capability(POWER) {
        let _ = power(Endpoint(init), POWER_OFF);
    }
}

#[unsafe(no_mangle)]
extern "C" fn login_is_ready() {
    // It can only fail without init, and then nobody waits.
    let _ = service::ready();
}

/// Logs text without the end of its line.
fn print(text: &[u8]) {
    for line in text.split(|byte| *byte == b'\n') {
        // The theme has no pointers for dragging things to other programs.
        if line.is_empty() || line.starts_with(b"could not load cursor") {
            continue;
        }
        let text = str::from_utf8(line).unwrap_or("not UTF-8");
        let _ = LOG.line(format_args!("login: {text}"));
    }
}
