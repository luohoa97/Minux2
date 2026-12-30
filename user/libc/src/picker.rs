//! `<minux/picker.h>`: asks the user for a file. The [picker](rt::picker) is another
//! program, and this one gets only the file that they pick.

use crate::{
    descriptors::{self, Open, ServedFile, What, add, fail},
    events,
    files::{self, Failure, Name},
    lock::{self, hold},
    service, signals,
};
use alloc::{format, rc::Rc};
use core::ffi::{CStr, c_char};
use rt::{
    Endpoint, clock,
    files::{HOMES, is_private},
    object::delete,
    picker::{self, AND_READ, IS_PATH, KEEP, Picker},
    shell::{BUS, PICKER, PICKER_FOR_PATHS},
    start,
};

/// How long the name of a file can be, in bytes.
const MAX_NAME: usize = 255;

/// How often to look for the user's answer, in milliseconds.
const LOOK_EVERY: u64 = 50;

impl From<picker::Failure> for Failure {
    fn from(failure: picker::Failure) -> Self {
        match failure {
            picker::Failure::Busy => Self::Busy,
            picker::Failure::Waiting => Self::TryAgain,
            picker::Failure::Cancelled => Self::Cancelled,
            picker::Failure::Refused => Self::Broken,
        }
    }
}

pub(crate) fn get() -> Result<Picker, Failure> {
    // A terminal like Konsole has two. The first one is what its shells introduce others with,
    // and the last one is its own.
    let last = |wanted: &str| {
        let all = start::page().capabilities();
        all.filter(|(name, _)| *name == wanted).last()
    };
    let (_, handle) = last(PICKER)
        .or_else(|| last(PICKER_FOR_PATHS))
        .ok_or(Failure::NotPermitted)?;
    Ok(Picker(Endpoint(handle)))
}

/// See `minux/picker.h`.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_picker_save(name: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) };
    match get().and_then(|picker| Ok(picker.save(name.to_bytes(), 0)?)) {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}

/// See `minux/picker.h`.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_picker_save_document(name: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) };
    match get().and_then(|picker| Ok(picker.save(name.to_bytes(), AND_READ)?)) {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}

/// See `minux/picker.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_picker_open() -> i32 {
    let _lock = hold();
    match get().and_then(|picker| Ok(picker.open()?)) {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}

/// See `minux/picker.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_picker_open_directory() -> i32 {
    let _lock = hold();
    match get().and_then(|picker| Ok(picker.open_directory()?)) {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}

/// See `minux/picker.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_picker_answer() -> i32 {
    let _lock = hold();
    open_answer().unwrap_or_else(fail)
}

fn open_answer() -> Result<i32, Failure> {
    let (grant, _) = get()?.answer()?;
    let file = service::open_grant(grant);
    let _ = delete(grant.0);
    let file = What::Served(ServedFile(file?));
    add(Rc::new(Open::new(file, false, true)))
}

/// See `minux/picker.h`.
///
/// # Safety
/// `path` must be valid for writes of `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_picker_path(path: *mut c_char, size: usize) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    match unsafe { mount_answer(path, size) } {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}

/// # Safety
/// The same as for [`minux_picker_path`].
unsafe fn mount_answer(to: *mut c_char, size: usize) -> Result<(), Failure> {
    let picker = get()?;
    let answer = picker.answer()?;
    // SAFETY: passed on to the caller.
    unsafe { mount_picked(picker, answer, None, to, size) }
}

/// If what the user picked has the name that someone typed, it gets that path, unless
/// something else is there.
///
/// # Safety
/// The same as for [`minux_picker_path`].
unsafe fn mount_picked(
    picker: Picker,
    (grant, number): (Endpoint, u64),
    typed: Option<(&Name, &[u8])>,
    to: *mut c_char,
    size: usize,
) -> Result<(), Failure> {
    let mut name = [0; MAX_NAME];
    let result = picker.name(&mut name).map_err(Failure::from);
    let result = result.and_then(|length| {
        let name = str::from_utf8(&name[..length]).map_err(|_| Failure::Broken)?;
        let is_it =
            |place: &Name| place.get().rsplit(|b| *b == b'/').next() == Some(name.as_bytes());
        let typed = typed.filter(|(place, _)| is_it(place));
        // Qt writes right into what is below `/picked`, because nothing else can be made there. In
        // a directory, programs can make a new file first, and keep the old one until it's done.
        let open = service::open_grant(grant)?;
        let status = service::with(|files| files.status(open, b""));
        service::close(open);
        let place = if status?.is_directory {
            "folders"
        } else {
            "picked"
        };
        let own = format!("/{place}/{number}/{name}");
        let (path, place) = match typed {
            Some((place, typed)) if files::find(place)?.is_none() => (typed, Some(*place)),
            _ => (own.as_bytes(), None),
        };
        if path.len() >= size {
            return Err(Failure::TooSmall);
        }
        match place {
            Some(place) => files::mount_at(place, grant)?,
            None => files::mount_again(&own, grant)?,
        }
        // SAFETY: it fits with the zero, and the caller guarantees the rest.
        unsafe {
            to.copy_from_nonoverlapping(path.as_ptr().cast(), path.len());
            to.add(path.len()).write(0);
        }
        Ok(())
    });
    let _ = delete(grant.0);
    result
}

/// Mounts a file that the user picked when the program asked the portal, if this is a path of
/// one, without `/picked/`. The portal only says that path, and the file waits at the picker.
/// It can be there again, because the user picked the same one again.
pub fn take(path: &[u8]) {
    let number = path.split(|byte| *byte == b'/').next().unwrap_or(path);
    let number = str::from_utf8(number).ok().and_then(|n| n.parse().ok());
    // Without the bus, there is no portal.
    if let Some(number) = number
        && start::capability(BUS).is_ok()
        && let Ok(picker) = get()
        && let Ok(grant) = picker.take(number)
    {
        // If that fails, there is no such file.
        let _ = mount_taken(picker, number, grant);
        let _ = delete(grant.0);
    }
}

fn mount_taken(picker: Picker, number: u64, grant: Endpoint) -> Result<(), Failure> {
    let mut name = [0; MAX_NAME];
    let length = picker.name_of(number, &mut name)?;
    let name = str::from_utf8(&name[..length]).map_err(|_| Failure::Broken)?;
    files::mount_again(&format!("/picked/{number}/{name}"), grant)
}

/// See `minux/picker.h`.
#[unsafe(no_mangle)]
extern "C" fn minux_picker_forget() {
    let _lock = hold();
    let _ = get().map(|picker| picker.forget());
}

// Paths that someone types.

/// What a program does with a file that it doesn't have.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Use {
    Open,
    /// Makes it, or replaces what is in it.
    Replace,
    /// Makes it, or goes on with what is in it.
    Change,
}

/// The rest of the path from the directory of the user who started the program, if it leads
/// to something that the picker shows.
fn from_home(name: &Name) -> Option<&[u8]> {
    /// The rest of a path from the directory with everyone's own ones.
    fn rest(path: &[u8]) -> Option<&[u8]> {
        let homes = HOMES.trim_start_matches('/').as_bytes();
        path.strip_prefix(homes)?.strip_prefix(b"/")
    }
    // A downloaded program has a directory of its own in there as `HOME`.
    let own = Name::new(start::variable("HOME")?.as_bytes()).ok()?;
    let user = rest(own.get())?.split(|byte| *byte == b'/').next()?;
    let path = rest(name.get())?.strip_prefix(user)?.strip_prefix(b"/")?;
    let mut parts = path.split(|byte| *byte == b'/');
    let is_hidden = parts.clone().any(|part| part.starts_with(b"."));
    (!is_hidden && !is_private(parts.next()?)).then_some(path)
}

/// Waits until the user picked something. A signal interrupts that in a program with one
/// thread, like reading from the terminal.
fn wait(picker: Picker) -> Result<(Endpoint, u64), Failure> {
    let handled = signals::interrupting();
    let look = || match picker.answer() {
        Err(picker::Failure::Waiting) if lock::is_on() || signals::interrupting() == handled => {
            None
        }
        Err(picker::Failure::Waiting) => Some(Err(Failure::Interrupted)),
        answer => Some(answer.map_err(Failure::from)),
    };
    let answer = events::wait(None, look, || Some(clock() + LOOK_EVERY));
    let answer = answer.expect("it has no end");
    if matches!(answer, Err(Failure::Interrupted)) {
        let _ = picker.forget();
    }
    answer
}

fn ask(path: &[u8], how: Use) -> Result<(Endpoint, u64), Failure> {
    let picker = get()?;
    match how {
        Use::Open => picker.open_path(path)?,
        Use::Replace => picker.save(path, AND_READ | IS_PATH)?,
        Use::Change => picker.save(path, AND_READ | IS_PATH | KEEP)?,
    }
    wait(picker)
}

/// For a program whose needs say `picker paths`, and a file that it doesn't have: asks the
/// user, who can pick another one, too. The program finds what they picked at the path that it
/// knows, until it ends. Returns whether there's something now.
pub(crate) fn file(name: &Name, how: Use) -> Result<bool, Failure> {
    if start::capability(PICKER_FOR_PATHS).is_err() {
        return Ok(false);
    }
    let Some(path) = from_home(name) else {
        return Ok(false);
    };
    let (grant, _) = ask(path, how)?;
    let result = files::mount_at(*name, grant);
    let _ = delete(grant.0);
    result.map(|()| true)
}

/// See `minux/picker.h`.
///
/// # Safety
/// `name` must be a C string, and `path` valid for writes of `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_picker_open_path(
    name: *const c_char,
    path: *mut c_char,
    size: usize,
) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let typed = unsafe { descriptors::path(name) };
    let name = Name::new(typed);
    let result = name.and_then(|name| {
        let picker = get()?;
        let mut place = from_home(&name).unwrap_or(b"").to_vec();
        if typed.ends_with(b"/") && !place.is_empty() {
            place.push(b'/');
        }
        let answer = ask(&place, Use::Open)?;
        // SAFETY: as above.
        unsafe { mount_picked(picker, answer, Some((&name, typed)), path, size) }
    });
    match result {
        Ok(()) => 0,
        Err(why) => fail(why),
    }
}
