//! What changes directories: removing, moving and making things.

use crate::{
    descriptors::{fail, is_file_open, path},
    files::{self, Failure, Kind},
    service,
};
use core::ffi::c_char;

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn unlink(name: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    remove_file(unsafe { path(name) }).map_or_else(fail, |()| 0)
}

fn remove_file(path: &[u8]) -> Result<(), Failure> {
    match files::find(path)? {
        None => Err(Failure::NotFound),
        Some(Kind::Directory) => Err(Failure::IsDirectory),
        // Its number could stand for another file soon.
        Some(Kind::File(file)) if is_file_open(file) => Err(Failure::Busy),
        Some(Kind::File(file)) => files::remove(file),
        Some(Kind::Served(at, rest)) => service::with(|files| files.remove_file(at, rest.get())),
    }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn rmdir(name: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    remove_directory(unsafe { path(name) }).map_or_else(fail, |()| 0)
}

fn remove_directory(path: &[u8]) -> Result<(), Failure> {
    match files::find(path)? {
        None => Err(Failure::NotFound),
        // It's only there because something is in it.
        Some(Kind::Directory) => Err(Failure::NotEmpty),
        Some(Kind::File(_)) => Err(Failure::NotDirectory),
        Some(Kind::Served(at, rest)) => {
            service::with(|files| files.remove_directory(at, rest.get()))
        }
    }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn remove(name: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    let path = unsafe { path(name) };
    let result = match remove_file(path) {
        Err(Failure::IsDirectory) => remove_directory(path),
        result => result,
    };
    result.map_or_else(fail, |()| 0)
}

/// Replaces a file that already has the new name. Directories in memory can't get
/// another.
///
/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn rename(from: *const c_char, to: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    let (from, to) = unsafe { (path(from), path(to)) };
    let rename = || {
        let file = match (files::find(from)?, files::find(to)?) {
            (None, _) => return Err(Failure::NotFound),
            (Some(Kind::Served(old_at, old)), Some(Kind::Served(new_at, new))) => {
                return service::with(|files| {
                    files.rename((old_at, old.get()), (new_at, new.get()))
                });
            }
            (Some(Kind::Served(..)), _) | (_, Some(Kind::Served(..))) => {
                return Err(Failure::Elsewhere);
            }
            (Some(Kind::Directory), _) => return Err(Failure::IsDirectory),
            (Some(Kind::File(file)), Some(Kind::File(old))) if old == file => return Ok(()),
            (Some(Kind::File(file)), None) => file,
            (Some(Kind::File(file)), Some(_)) => {
                remove_file(to)?;
                file
            }
        };
        files::rename(file, to)
    };
    rename().map_or_else(fail, |()| 0)
}

/// Directories in memory come from the names of files, so there this only checks
/// that nothing has the name.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn mkdir(name: *const c_char, _mode: u32) -> i32 {
    // SAFETY: the caller guarantees it.
    let result = files::find(unsafe { path(name) }).and_then(|found| match found {
        None => Ok(()),
        Some(Kind::File(_) | Kind::Directory) => Err(Failure::Exists),
        Some(Kind::Served(at, rest)) => service::with(|files| files.make_directory(at, rest.get())),
    });
    result.map_or_else(fail, |()| 0)
}
