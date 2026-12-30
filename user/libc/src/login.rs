//! `<minux/login.h>`: what a login screen written in C or C++ needs. The service for
//! [accounts](rt::accounts) knows the passwords, and init starts the desktop.
//!
//! Nothing here takes the lock, because checking a password takes long, and the program goes
//! on drawing in another thread.

use crate::{descriptors::fail, files::Failure, posix::set_errno};
use core::ffi::{CStr, c_char};
use rt::{
    Endpoint,
    accounts::{Accounts, Answer, Name, flags},
    services::{self, POWER_OFF, REBOOT, power},
    shell::{ACCOUNTS, POWER},
    start,
};

/// What the TPM had for the home is gone.
const ENOKEY: i32 = 126;

fn accounts() -> Result<Accounts, Failure> {
    let handle = start::capability(ACCOUNTS).map_err(|_| Failure::NotPermitted)?;
    Ok(Accounts(Endpoint(handle)))
}

fn number(result: Result<i32, Failure>) -> i32 {
    result.unwrap_or_else(fail)
}

fn check(answer: Result<Answer, abi::Error>) -> Result<i32, Failure> {
    match answer.map_err(|_| Failure::Broken)? {
        Answer::Done => Ok(0),
        Answer::WrongPassword | Answer::TooLong => Err(Failure::NotAllowed),
        Answer::TooOften => Err(Failure::TryAgain),
        Answer::Unknown => Err(Failure::NotFound),
        Answer::NotAllowed => Err(Failure::NotPermitted),
        _ => Err(Failure::Broken),
    }
}

/// See `minux/login.h`.
///
/// # Safety
/// `name` must be valid for writes of `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_login_user(user: i32, name: *mut c_char, size: usize) -> i32 {
    let find = || {
        let user = usize::try_from(user).map_err(|_| Failure::NotFound)?;
        let listed = accounts()?.list().nth(user).ok_or(Failure::NotFound)?;
        let text = listed.user.name;
        let text = text.as_str();
        if text.len() >= size {
            return Err(Failure::TooSmall);
        }
        // SAFETY: it fits with the zero, and the caller guarantees the rest.
        unsafe {
            name.copy_from_nonoverlapping(text.as_ptr().cast(), text.len());
            name.add(text.len()).write(0);
        }
        Ok(i32::from(listed.flags & flags::HAS_PASSWORD != 0))
    };
    number(find())
}

/// See `minux/login.h`.
///
/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_login_check(name: *const c_char, password: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    let (name, password) = unsafe { (CStr::from_ptr(name), CStr::from_ptr(password)) };
    let ask = || {
        let name = name.to_str().ok().filter(|name| Name::is_fine(name));
        let name = Name::new(name.ok_or(Failure::NotFound)?);
        match accounts()?.check(name, password.to_bytes()) {
            Ok(Answer::NeedsRecovery) => Ok(set_errno(ENOKEY)),
            answer => check(answer),
        }
    };
    number(ask())
}

/// See `minux/login.h`.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_login_wait(name: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) };
    let ask = || {
        let name = Name::new(name.to_str().map_err(|_| Failure::NotFound)?);
        let seconds = accounts()?.wait(name).map_err(|_| Failure::Broken)?;
        Ok(seconds.try_into().unwrap_or(i32::MAX))
    };
    number(ask())
}

/// See `minux/login.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_login_enter() -> i32 {
    number(accounts().and_then(|accounts| check(accounts.enter())))
}

/// See `minux/login.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_login_moves() -> i32 {
    let moves = accounts().ok().and_then(|accounts| accounts.moves().ok());
    let percent = moves.flatten().map(i32::try_from);
    percent.and_then(Result::ok).unwrap_or(-1)
}

fn ask_init(what: u64) -> i32 {
    let ask = || {
        let init = start::capability(POWER).map_err(|_| Failure::NotPermitted)?;
        match power(Endpoint(init), what) {
            Ok(services::Answer::Done) => Ok(0),
            _ => Err(Failure::Broken),
        }
    };
    number(ask())
}

/// See `minux/login.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_login_turn_off() -> i32 {
    ask_init(POWER_OFF)
}

/// See `minux/login.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_login_reboot() -> i32 {
    ask_init(REBOOT)
}
