//! The files that `fopen` finds. A program only has those that it was handed and
//! passed to [`add`], and those it writes itself, which are gone when it ends.

use crate::{
    Local,
    heap::{free, realloc},
};
use core::ptr::{self, null_mut};

const MAX_FILES: usize = 32;
const MAX_NAME: usize = 64;

#[derive(Clone, Copy)]
struct File {
    name: [u8; MAX_NAME],
    name_length: usize,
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
    NoMemory = 12,
    NotAllowed = 13,
    TooMany = 28,
    NameTooLong = 36,
}

fn new(name: &[u8], data: *mut u8, length: usize, room: Option<usize>) -> Result<usize, Failure> {
    let mut copy = [0; MAX_NAME];
    let place = copy.get_mut(..name.len()).ok_or(Failure::NameTooLong)?;
    place.copy_from_slice(name);
    FILES.with(|files| {
        let i = files.iter().position(Option::is_none);
        let i = i.ok_or(Failure::TooMany)?;
        files[i] = Some(File {
            name: copy,
            name_length: name.len(),
            data,
            length,
            room,
        });
        Ok(i)
    })
}

/// Lets C code read this as a file.
pub fn add(name: &str, data: &'static [u8]) -> Result<(), Failure> {
    new(name.as_bytes(), data.as_ptr().cast_mut(), data.len(), None).map(|_| ())
}

pub(crate) fn find(name: &[u8]) -> Option<usize> {
    let is_it = |file: &Option<File>| {
        file.as_ref()
            .is_some_and(|file| &file.name[..file.name_length] == name)
    };
    FILES.with(|files| files.iter().position(is_it))
}

fn with<R>(i: usize, f: impl FnOnce(&mut File) -> R) -> Result<R, Failure> {
    FILES.with(|files| files[i].as_mut().map(f).ok_or(Failure::NotFound))
}

/// Finds a file to write to, or makes one. Empties it if asked.
pub(crate) fn find_for_writing(name: &[u8], empty: bool) -> Result<usize, Failure> {
    let Some(i) = find(name) else {
        return new(name, null_mut(), 0, Some(0));
    };
    with(i, |file| {
        if file.room.is_none() {
            return Err(Failure::NotAllowed);
        }
        if empty {
            file.length = 0;
        }
        Ok(i)
    })?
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

pub(crate) fn rename(i: usize, name: &[u8]) -> Result<(), Failure> {
    let mut copy = [0; MAX_NAME];
    let place = copy.get_mut(..name.len()).ok_or(Failure::NameTooLong)?;
    place.copy_from_slice(name);
    with(i, |file| {
        file.room.ok_or(Failure::NotAllowed)?;
        (file.name, file.name_length) = (copy, name.len());
        Ok(())
    })?
}
