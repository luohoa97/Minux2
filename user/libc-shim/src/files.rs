//! The files that C code finds. A program only has those that it was handed and
//! passed to [`add`], and those it writes itself, which are gone when it ends.
//!
//! There are no directories of their own. If a file is called `etc/fonts/a.conf`,
//! then `etc` and `etc/fonts` are directories. The current directory is always the
//! one at the top, so `/etc` and `etc` are the same.

use crate::{
    Local,
    heap::{free, realloc},
};
use core::ptr::{self, null_mut};

const MAX_FILES: usize = 64;
const MAX_NAME: usize = 128;

#[derive(Clone, Copy)]
struct Name {
    bytes: [u8; MAX_NAME],
    length: usize,
}

impl Name {
    /// Removes what makes no difference in a path: slashes at both ends, double
    /// slashes, `.`, and `..` with what it goes back from.
    fn new(path: &[u8]) -> Result<Self, Failure> {
        if path.is_empty() {
            return Err(Failure::NotFound);
        }
        let mut name = Self {
            bytes: [0; MAX_NAME],
            length: 0,
        };
        for part in path.split(|b| *b == b'/') {
            match part {
                b"" | b"." => {}
                b".." => {
                    let last = name.get().iter().rposition(|b| *b == b'/');
                    name.length = last.unwrap_or(0);
                }
                part => {
                    if name.length > 0 {
                        name.push(b"/")?;
                    }
                    name.push(part)?;
                }
            }
        }
        Ok(name)
    }

    fn push(&mut self, more: &[u8]) -> Result<(), Failure> {
        let place = self.bytes.get_mut(self.length..self.length + more.len());
        place.ok_or(Failure::NameTooLong)?.copy_from_slice(more);
        self.length += more.len();
        Ok(())
    }

    fn get(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    /// If this is inside of a directory, the rest of its path from there.
    fn inside(&self, directory: &Self) -> Option<&[u8]> {
        if directory.length == 0 {
            return Some(self.get());
        }
        self.get().strip_prefix(directory.get())?.strip_prefix(b"/")
    }
}

#[derive(Clone, Copy)]
struct File {
    name: Name,
    data: *mut u8,
    length: usize,
    /// How much memory there is. None if the file can't change, because its memory
    /// isn't from the heap.
    room: Option<usize>,
}

static FILES: Local<[Option<File>; MAX_FILES]> = Local::new([None; MAX_FILES]);

/// Why something failed, as C sees it.
#[derive(Clone, Copy, Debug)]
#[repr(i32)]
pub enum Failure {
    NotFound = 2,
    NotOpen = 9,
    NoMemory = 12,
    NotAllowed = 13,
    Busy = 16,
    Exists = 17,
    NotDirectory = 20,
    IsDirectory = 21,
    TooManyOpen = 24,
    TooMany = 28,
    NameTooLong = 36,
}

/// What a path leads to.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Kind {
    File(usize),
    Directory,
}

fn new(name: Name, data: *mut u8, length: usize, room: Option<usize>) -> Result<usize, Failure> {
    FILES.with(|files| {
        let i = files.iter().position(Option::is_none);
        let i = i.ok_or(Failure::TooMany)?;
        files[i] = Some(File {
            name,
            data,
            length,
            room,
        });
        Ok(i)
    })
}

/// Lets C code read this as a file.
pub fn add(name: &str, data: &'static [u8]) -> Result<(), Failure> {
    let name = Name::new(name.as_bytes())?;
    new(name, data.as_ptr().cast_mut(), data.len(), None).map(|_| ())
}

pub(crate) fn find(path: &[u8]) -> Result<Option<Kind>, Failure> {
    let name = Name::new(path)?;
    let found = FILES.with(|files| {
        let mut all = files.iter().enumerate();
        all.find_map(|(i, file)| {
            let file = file.as_ref()?;
            if file.name.get() == name.get() {
                return Some(Kind::File(i));
            }
            file.name.inside(&name).map(|_| Kind::Directory)
        })
    });
    // The top is there even without files.
    Ok(found.or((name.length == 0).then_some(Kind::Directory)))
}

/// Calls `f` with the next name in a directory, and whether that's a directory
/// itself. Returns whether there was one. `next` starts at 0.
pub(crate) fn list(path: &[u8], next: &mut usize, f: impl FnOnce(&[u8], bool)) -> bool {
    let Ok(directory) = Name::new(path) else {
        return false;
    };
    FILES.with(|files| {
        // The first part of a file's path from there.
        let child = |file: &Option<File>| {
            let rest = file.as_ref()?.name;
            let rest = rest.inside(&directory)?;
            let end = rest.iter().position(|b| *b == b'/');
            let mut name = Name {
                bytes: [0; MAX_NAME],
                length: 0,
            };
            name.push(&rest[..end.unwrap_or(rest.len())]).ok()?;
            Some((name, end.is_some()))
        };
        while let Some(file) = files.get(*next) {
            let before = &files[..*next];
            *next += 1;
            let Some((name, is_directory)) = child(file) else {
                continue;
            };
            // Another file in the same directory was first.
            let is_same = |(other, _): (Name, bool)| other.get() == name.get();
            if before.iter().filter_map(child).any(is_same) {
                continue;
            }
            f(name.get(), is_directory);
            return true;
        }
        false
    })
}

fn with<R>(i: usize, f: impl FnOnce(&mut File) -> R) -> Result<R, Failure> {
    FILES.with(|files| files[i].as_mut().map(f).ok_or(Failure::NotFound))
}

/// Makes an empty file. There must not be one.
pub(crate) fn create(path: &[u8]) -> Result<usize, Failure> {
    new(Name::new(path)?, null_mut(), 0, Some(0))
}

/// Checks that a file can be written to. Empties it if asked.
pub(crate) fn prepare_to_write(i: usize, empty: bool) -> Result<(), Failure> {
    with(i, |file| {
        file.room.ok_or(Failure::NotAllowed)?;
        if empty {
            file.length = 0;
        }
        Ok(())
    })?
}

pub(crate) fn can_change(i: usize) -> bool {
    with(i, |file| file.room.is_some()).unwrap_or(false)
}

pub(crate) fn length(i: usize) -> usize {
    with(i, |file| file.length).unwrap_or(0)
}

/// Copies bytes from a place in the file, and returns how many there were.
///
/// # Safety
/// `to` must have room for `length` bytes, outside of the file.
pub(crate) unsafe fn read(i: usize, from: usize, to: *mut u8, length: usize) -> usize {
    with(i, |file| {
        let length = length.min(file.length.saturating_sub(from));
        if length > 0 {
            // SAFETY: the file has that many from there on, and the caller
            // guarantees the rest.
            unsafe { ptr::copy_nonoverlapping(file.data.add(from), to, length) };
        }
        length
    })
    .unwrap_or(0)
}

/// Writes all bytes at a place in the file. It grows as needed, with zeros in any
/// gap.
pub(crate) fn write(i: usize, at: usize, bytes: &[u8]) -> Result<(), Failure> {
    let end = at.checked_add(bytes.len()).ok_or(Failure::NoMemory)?;
    with(i, |file| {
        let room = file.room.ok_or(Failure::NotAllowed)?;
        if end > room {
            let more = end.max(room * 2).max(256);
            // SAFETY: the data is null or from the heap.
            let data = unsafe { realloc(file.data, more) };
            if data.is_null() {
                return Err(Failure::NoMemory);
            }
            (file.data, file.room) = (data, Some(more));
        }
        // SAFETY: there is room up to `end` now, and nobody can have a slice of
        // the file's own memory.
        unsafe {
            if at > file.length {
                file.data.add(file.length).write_bytes(0, at - file.length);
            }
            if !bytes.is_empty() {
                ptr::copy_nonoverlapping(bytes.as_ptr(), file.data.add(at), bytes.len());
            }
        }
        file.length = file.length.max(end);
        Ok(())
    })?
}

/// The caller must make sure that the file isn't open.
pub(crate) fn remove(i: usize) -> Result<(), Failure> {
    let (data, room) = with(i, |file| (file.data, file.room))?;
    room.ok_or(Failure::NotAllowed)?;
    // SAFETY: it's null or from the heap, and only the file used it.
    unsafe { free(data) };
    FILES.with(|files| files[i] = None);
    Ok(())
}

pub(crate) fn rename(i: usize, path: &[u8]) -> Result<(), Failure> {
    let name = Name::new(path)?;
    with(i, |file| {
        file.room.ok_or(Failure::NotAllowed)?;
        file.name = name;
        Ok(())
    })?
}
