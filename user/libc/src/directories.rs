//! `opendir` and `readdir`.

use crate::{
    descriptors::{AT_FDCWD, What, close, fail, get, name_at, open_path},
    files::{self, Failure},
    heap::{free, malloc},
    lock::hold,
    service,
};
use core::{ffi::c_char, ptr::null_mut};
use rt::files::{MAX_NAME, entry};

/// `struct dirent`, as on Linux.
#[repr(C)]
pub struct Entry {
    number: u64,
    next: i64,
    length: u16,
    kind: u8,
    name: [u8; 256],
}

/// The entries that every directory has, before all others.
const FIXED: [&[u8]; 2] = [b".", b".."];

/// What a `DIR *` points to.
pub struct Listing {
    /// The open directory.
    number: i32,
    /// Where the next entry is. After those in [`FIXED`], it counts on from there.
    place: u64,
    entry: Entry,
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn opendir(name: *const c_char) -> *mut Listing {
    let _lock = hold();
    const O_DIRECTORY: i32 = 0o200000;
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(AT_FDCWD, name) };
    match name.and_then(|name| open_path(name, O_DIRECTORY)) {
        Ok(number) => {
            let listing = fdopendir(number);
            if listing.is_null() {
                close(number);
            }
            listing
        }
        Err(why) => {
            fail(why);
            null_mut()
        }
    }
}

/// Lists an open directory. The number belongs to the listing after that.
#[unsafe(no_mangle)]
extern "C" fn fdopendir(number: i32) -> *mut Listing {
    let _lock = hold();
    let check = || {
        let open = get(number)?;
        match &open.what {
            What::Directory => Ok(()),
            What::Served(file) => {
                match service::with(|files| files.status(file.0, b""))?.is_directory {
                    true => Ok(()),
                    false => Err(Failure::NotDirectory),
                }
            }
            _ => Err(Failure::NotDirectory),
        }
    };
    if let Err(why) = check() {
        fail(why);
        return null_mut();
    }
    let listing = malloc(size_of::<Listing>()).cast::<Listing>();
    if listing.is_null() {
        fail(Failure::NoMemory);
        return null_mut();
    }
    let entry = Entry {
        number: 0,
        next: 0,
        length: size_of::<Entry>() as u16,
        kind: 0,
        name: [0; 256],
    };
    // SAFETY: it's new, and has the right size.
    unsafe {
        listing.write(Listing {
            number,
            place: 0,
            entry,
        });
    }
    listing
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

/// Starts with `.` and `..`, as on Linux. KDE only learns from `.` whether it may write to an
/// empty directory.
///
/// # Safety
/// It must come from [`opendir`] or [`fdopendir`].
#[unsafe(no_mangle)]
unsafe extern "C" fn readdir(listing: *mut Listing) -> *mut Entry {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let listing = unsafe { &mut *listing };
    match listing.next() {
        Ok(true) => &raw mut listing.entry,
        Ok(false) => null_mut(),
        Err(why) => {
            fail(why);
            null_mut()
        }
    }
}

impl Listing {
    /// Reads the next entry. Returns whether there was one.
    fn next(&mut self) -> Result<bool, Failure> {
        let open = get(self.number)?;
        let entry = &mut self.entry;
        let fixed = FIXED.len() as u64;
        let Some(place) = self.place.checked_sub(fixed) else {
            entry.set(FIXED[self.place as usize], true);
            // Only `stat` knows the real one, and with 0 it would count as removed.
            entry.number = 1;
            self.place += 1;
            entry.next = self.place as i64;
            return Ok(true);
        };
        if let What::Served(file) = &open.what {
            // Room for one at a time.
            let mut space = [0; entry::size(MAX_NAME)];
            let mut found = service::with(|files| files.list(file.0, place, &mut space))?;
            let Some(found) = found.next() else {
                return Ok(false);
            };
            entry.set(found.name, found.is_directory);
            entry.number = found.number;
            self.place = fixed + found.place;
        } else {
            let name = open.name.ok_or(Failure::NotDirectory)?;
            let mut next = place as usize;
            let set = |name: &[u8], is_directory| entry.set(name, is_directory);
            if !files::list(&name, &mut next, set) {
                return Ok(false);
            }
            entry.number = next as u64;
            self.place = fixed + next as u64;
        }
        entry.next = self.place as i64;
        Ok(true)
    }
}

/// # Safety
/// It must come from [`opendir`] or [`fdopendir`].
#[unsafe(no_mangle)]
unsafe extern "C" fn rewinddir(listing: *mut Listing) {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { (*listing).place = 0 };
}

/// # Safety
/// It must come from [`opendir`] or [`fdopendir`].
#[unsafe(no_mangle)]
unsafe extern "C" fn dirfd(listing: *mut Listing) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { (*listing).number }
}

/// # Safety
/// It must come from [`opendir`] or [`fdopendir`], and nothing may use it any more.
#[unsafe(no_mangle)]
unsafe extern "C" fn closedir(listing: *mut Listing) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe {
        let number = (*listing).number;
        free(listing.cast());
        close(number)
    }
}

/// # Safety
/// It must come from [`opendir`] or [`fdopendir`].
#[unsafe(no_mangle)]
unsafe extern "C" fn telldir(listing: *mut Listing) -> i64 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { (*listing).place as i64 }
}

/// # Safety
/// It must come from [`opendir`] or [`fdopendir`].
#[unsafe(no_mangle)]
unsafe extern "C" fn seekdir(listing: *mut Listing, place: i64) {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { (*listing).place = place as u64 };
}

/// # Safety
/// The listing must come from [`opendir`] or [`fdopendir`], and the others be valid for a
/// write.
#[unsafe(no_mangle)]
unsafe extern "C" fn readdir_r(
    listing: *mut Listing,
    to: *mut Entry,
    result: *mut *mut Entry,
) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe {
        let listing = &mut *listing;
        let found = listing.next();
        result.write(null_mut());
        match found {
            Ok(true) => {
                to.copy_from_nonoverlapping(&raw const listing.entry, 1);
                result.write(to);
                0
            }
            Ok(false) => 0,
            Err(why) => {
                fail(why);
                *crate::threads::errno()
            }
        }
    }
}
