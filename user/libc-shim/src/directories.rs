//! `opendir` and `readdir`.

use crate::{
    descriptors::{fail, path},
    files::{self, Failure, Kind},
    heap::{free, malloc},
    service,
};
use core::{ffi::c_char, ptr::null_mut};
use rt::files::{MAX_NAME, entry, flags};

/// `struct dirent`, as on Linux.
#[repr(C)]
pub struct Entry {
    number: u64,
    next: i64,
    length: u16,
    kind: u8,
    name: [u8; 256],
}

enum Source {
    /// A path in memory, from `strdup`, and what is next.
    Memory(*mut c_char, usize),
    /// An open directory, and the place of the last entry.
    Service(rt::files::Open, u64),
}

/// What a `DIR *` points to.
pub struct Listing {
    from: Source,
    entry: Entry,
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn opendir(name: *const c_char) -> *mut Listing {
    // SAFETY: the caller guarantees it.
    unsafe { open_listing(name) }.unwrap_or_else(|why| {
        fail(why);
        null_mut()
    })
}

/// # Safety
/// `name` must be a C string.
unsafe fn open_listing(name: *const c_char) -> Result<*mut Listing, Failure> {
    // SAFETY: the caller guarantees it.
    let from = match files::find(unsafe { path(name) })? {
        None => return Err(Failure::NotFound),
        Some(Kind::File(_)) => return Err(Failure::NotDirectory),
        Some(Kind::Directory) => {
            // SAFETY: as above.
            let copy = unsafe { crate::string::strdup(name) };
            if copy.is_null() {
                return Err(Failure::NoMemory);
            }
            Source::Memory(copy, 0)
        }
        Some(Kind::Served(at, rest)) => {
            let flags = flags::READ | flags::DIRECTORY;
            Source::Service(service::with(|files| files.open(at, rest.get(), flags))?, 0)
        }
    };
    let listing = malloc(size_of::<Listing>()).cast::<Listing>();
    if listing.is_null() {
        from.close();
        return Err(Failure::NoMemory);
    }
    let entry = Entry {
        number: 0,
        next: 0,
        length: size_of::<Entry>() as u16,
        kind: 0,
        name: [0; 256],
    };
    // SAFETY: it's new, and has the right size.
    unsafe { listing.write(Listing { from, entry }) };
    Ok(listing)
}

impl Source {
    fn close(&self) {
        match *self {
            // SAFETY: it's from `strdup`, and nothing uses it any more.
            Self::Memory(path, _) => unsafe { free(path.cast()) },
            Self::Service(open, _) => service::close(open),
        }
    }
}

impl Entry {
    fn set(&mut self, name: &[u8], is_directory: bool) {
        const DIRECTORY: u8 = 4;
        const FILE: u8 = 8;
        self.name = [0; 256];
        self.name[..name.len()].copy_from_slice(name);
        self.kind = if is_directory { DIRECTORY } else { FILE };
    }
}

/// Leaves out `.` and `..`, which it may.
///
/// # Safety
/// It must come from [`opendir`].
#[unsafe(no_mangle)]
unsafe extern "C" fn readdir(listing: *mut Listing) -> *mut Entry {
    // SAFETY: the caller guarantees it.
    let Listing { from, entry } = unsafe { &mut *listing };
    match from {
        Source::Memory(name, next) => {
            // SAFETY: it's from `strdup`.
            let path = unsafe { path(*name) };
            let set = |name: &[u8], is_directory| entry.set(name, is_directory);
            if !files::list(path, next, set) {
                return null_mut();
            }
            entry.number = *next as u64;
            entry.next = *next as i64;
        }
        Source::Service(open, place) => {
            // Room for one at a time.
            let mut space = [0; entry::size(MAX_NAME)];
            let found = service::with(|files| files.list(*open, *place, &mut space));
            let found = match found {
                Ok(mut found) => found.next(),
                Err(why) => {
                    fail(why);
                    None
                }
            };
            let Some(found) = found else {
                return null_mut();
            };
            entry.set(found.name, found.is_directory);
            entry.number = found.number;
            entry.next = found.place as i64;
            *place = found.place;
        }
    }
    entry
}

/// # Safety
/// It must come from [`opendir`], and nothing may use it any more.
#[unsafe(no_mangle)]
unsafe extern "C" fn closedir(listing: *mut Listing) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe {
        (*listing).from.close();
        free(listing.cast());
    }
    0
}
