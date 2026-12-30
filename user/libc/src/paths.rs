//! What changes directories: removing, moving and making things. Also the current
//! directory.
//!
//! Functions that end in `at` take an open directory that paths start from.

use crate::{
    compositor,
    descriptors::{AT_FDCWD, fail, get, name_at, special},
    files::{self, Failure, Kind, Name},
    heap::malloc,
    lock::hold,
    service,
    status::status_of,
};
use core::{ffi::c_char, ptr::null_mut};

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn unlink(name: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { unlinkat(AT_FDCWD, name, 0) }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn unlinkat(directory: i32, name: *const c_char, flags: i32) -> i32 {
    let _lock = hold();
    const AT_REMOVEDIR: i32 = 0x200;
    let remove = match flags & AT_REMOVEDIR {
        0 => remove_file,
        _ => remove_directory,
    };
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(directory, name) };
    name.and_then(|name| remove(&name))
        .map_or_else(fail, |()| 0)
}

fn remove_file(name: &Name) -> Result<(), Failure> {
    match files::find(name)? {
        // Such as `/dev/null`.
        None if special(name).is_some() => Err(Failure::NotAllowed),
        None => Err(Failure::NotFound),
        Some(Kind::Directory) => Err(Failure::IsDirectory),
        // Its number could stand for another file soon.
        Some(Kind::File(file)) if files::is_open(file) => Err(Failure::Busy),
        Some(Kind::File(file)) => files::remove(file),
        Some(Kind::Served(at, rest)) => service::with(|files| files.remove_file(at, rest.get())),
    }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn rmdir(name: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(AT_FDCWD, name) };
    name.and_then(|name| remove_directory(&name))
        .map_or_else(fail, |()| 0)
}

fn remove_directory(name: &Name) -> Result<(), Failure> {
    match files::find(name)? {
        None => Err(Failure::NotFound),
        Some(Kind::Directory) if files::is_real(name) => Err(Failure::NotAllowed),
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
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(AT_FDCWD, name) };
    let result = name.and_then(|name| match remove_file(&name) {
        Err(Failure::IsDirectory) => remove_directory(&name),
        result => result,
    });
    result.map_or_else(fail, |()| 0)
}

/// Replaces a file that already has the new name. Directories in memory can't get
/// another.
///
/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn rename(from: *const c_char, to: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { renameat(AT_FDCWD, from, AT_FDCWD, to) }
}

/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn renameat(
    old_directory: i32,
    from: *const c_char,
    new_directory: i32,
    to: *const c_char,
) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let (from, to) = unsafe { (name_at(old_directory, from), name_at(new_directory, to)) };
    let rename = || {
        let (from, to) = (from?, to?);
        let file = match (files::find(&from)?, files::find(&to)?) {
            (None, _) => return Err(Failure::NotFound),
            (Some(Kind::Served(old_at, old)), Some(Kind::Served(new_at, new))) => {
                return service::with(|files| {
                    files.rename((old_at, old.get()), (new_at, new.get()))
                });
            }
            // Or the program would try to copy it there.
            (_, None) if !files::keeps_new(&to.parent()) => return Err(Failure::NotAllowed),
            (Some(Kind::Directory), _) if files::is_real(&from) => {
                return Err(Failure::NotAllowed);
            }
            (Some(Kind::Served(..)), _) | (_, Some(Kind::Served(..))) => {
                return Err(Failure::Elsewhere);
            }
            (Some(Kind::Directory), _) => return Err(Failure::IsDirectory),
            (Some(Kind::File(file)), Some(Kind::File(old))) if old == file => return Ok(()),
            (Some(Kind::File(file)), None) => file,
            (Some(Kind::File(file)), Some(_)) => {
                remove_file(&to)?;
                file
            }
        };
        files::rename(file, to)
    };
    rename().map_or_else(fail, |()| 0)
}

/// Directories in memory come from the names of files, so there this only checks that
/// nothing has the name, and that the program could make a file in it.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn mkdir(name: *const c_char, mode: u32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { mkdirat(AT_FDCWD, name, mode) }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn mkdirat(directory: i32, name: *const c_char, _mode: u32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(directory, name) };
    name.and_then(|name| make_directory(&name))
        .map_or_else(fail, |()| 0)
}

pub fn make_directory(name: &Name) -> Result<(), Failure> {
    match files::find(name)? {
        None if files::keeps_new(&name.parent()) || is_for_sockets(name) => Ok(()),
        // Nothing would be there afterwards.
        None => Err(Failure::NotAllowed),
        Some(Kind::File(_) | Kind::Directory) => Err(Failure::Exists),
        // A connection starts there, so it exists.
        Some(Kind::Served(_, rest)) if rest.get().is_empty() => Err(Failure::Exists),
        Some(Kind::Served(at, rest)) => service::with(|files| files.make_directory(at, rest.get())),
    }
}

/// Whether this is where programs with windows look for sockets. There is no such directory,
/// because any address leads to the compositor, but Qt gives up on it if it can't make it.
fn is_for_sockets(name: &Name) -> bool {
    name.get() == b"run" && compositor::is_granted()
}

// The current directory.

/// Allocates memory for the path if `to` is null.
///
/// # Safety
/// `to` must be null or have room for `size` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn getcwd(to: *mut c_char, size: usize) -> *mut c_char {
    let _lock = hold();
    // SAFETY: passed on to the caller.
    unsafe { give_path(&Name::current(), to, size) }
}

/// The path without `.`, `..` and links, of which there are none. Allocates memory for
/// it if `to` is null.
///
/// # Safety
/// `name` must be a C string, and `to` null or with room for `PATH_MAX` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn realpath(name: *const c_char, to: *mut c_char) -> *mut c_char {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(AT_FDCWD, name) };
    match name.and_then(|name| status_of(&name).map(|_| name)) {
        // SAFETY: as above.
        Ok(name) => unsafe { give_path(&name, to, if to.is_null() { 0 } else { PATH_MAX }) },
        Err(why) => {
            fail(why);
            null_mut()
        }
    }
}

const PATH_MAX: usize = 4096;

/// # Safety
/// As for [`getcwd`].
unsafe fn give_path(name: &Name, to: *mut c_char, size: usize) -> *mut c_char {
    let path = name.get();
    // With a slash and a zero.
    let needed = path.len() + 2;
    let to = match to.is_null() {
        true => malloc(needed.max(size)).cast(),
        false if size < needed => {
            fail(Failure::TooSmall);
            return null_mut();
        }
        false => to.cast::<u8>(),
    };
    if to.is_null() {
        return null_mut();
    }
    // SAFETY: there is room.
    unsafe {
        to.write(b'/');
        to.add(1)
            .copy_from_nonoverlapping(path.as_ptr(), path.len());
        to.add(needed - 1).write(0);
    }
    to.cast()
}

pub(crate) fn change_directory(name: Name) -> Result<(), Failure> {
    let is_directory = match files::find(&name)? {
        None => return Err(Failure::NotFound),
        Some(Kind::Directory) => true,
        Some(Kind::File(_)) => false,
        Some(Kind::Served(at, rest)) => {
            service::with(|files| files.status(at, rest.get()))?.is_directory
        }
    };
    if !is_directory {
        return Err(Failure::NotDirectory);
    }
    name.make_current();
    Ok(())
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn chdir(name: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(AT_FDCWD, name) };
    name.and_then(change_directory).map_or_else(fail, |()| 0)
}

#[unsafe(no_mangle)]
extern "C" fn fchdir(number: i32) -> i32 {
    let _lock = hold();
    let name = get(number).and_then(|open| open.name.ok_or(Failure::NotDirectory));
    name.and_then(change_directory).map_or_else(fail, |()| 0)
}

// Links and special files. There are none, and nobody can make one.

/// Fails for every file that exists, because none is a link.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn readlinkat(
    directory: i32,
    name: *const c_char,
    _to: *mut c_char,
    _size: usize,
) -> isize {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(directory, name) };
    let status = name.and_then(|name| status_of(&name));
    fail(status.err().unwrap_or(Failure::BadArgument)) as isize
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn readlink(name: *const c_char, to: *mut c_char, size: usize) -> isize {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { readlinkat(AT_FDCWD, name, to, size) }
}

#[unsafe(no_mangle)]
extern "C" fn symlink(_to: *const c_char, _name: *const c_char) -> i32 {
    let _lock = hold();
    fail(Failure::NotPermitted)
}

#[unsafe(no_mangle)]
extern "C" fn symlinkat(_to: *const c_char, _directory: i32, _name: *const c_char) -> i32 {
    let _lock = hold();
    fail(Failure::NotPermitted)
}

#[unsafe(no_mangle)]
extern "C" fn link(_from: *const c_char, _name: *const c_char) -> i32 {
    let _lock = hold();
    fail(Failure::NotPermitted)
}

#[unsafe(no_mangle)]
extern "C" fn linkat(
    _from_directory: i32,
    _from: *const c_char,
    _directory: i32,
    _name: *const c_char,
    _flags: i32,
) -> i32 {
    let _lock = hold();
    fail(Failure::NotPermitted)
}

#[unsafe(no_mangle)]
extern "C" fn mknodat(_directory: i32, _name: *const c_char, _mode: u32, _device: u64) -> i32 {
    let _lock = hold();
    fail(Failure::NotPermitted)
}
