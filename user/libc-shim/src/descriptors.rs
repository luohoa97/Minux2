//! `open`, `read`, `stat` and so on: files by number, and everything about them
//! that isn't kept in the file itself. [`crate::files`] has the files.

use crate::{
    Local,
    files::{self, Failure, Kind},
    heap::{self, free, malloc},
    posix::{EBADF, EINVAL, output, set_errno},
};
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::null_mut,
    slice,
};

const MAX_DESCRIPTORS: usize = 64;

/// What a number stands for. Copies made with `dup` share this.
#[derive(Clone, Copy)]
struct Open {
    what: What,
    position: usize,
    can_read: bool,
    can_write: bool,
    /// Writes always go to the end.
    appends: bool,
    /// How many numbers there are for it. It's free if there are none.
    users: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    /// Always at its end.
    Input,
    /// The program's output.
    Output,
    File(usize),
    Directory,
}

const fn standard(what: What, users: usize) -> Open {
    Open {
        what,
        position: 0,
        can_read: matches!(what, What::Input),
        can_write: matches!(what, What::Output),
        appends: false,
        users,
    }
}

struct Table {
    /// Which of `open` each number stands for.
    numbers: [Option<usize>; MAX_DESCRIPTORS],
    open: [Open; MAX_DESCRIPTORS],
}

static TABLE: Local<Table> = Local::new({
    let mut numbers = [None; MAX_DESCRIPTORS];
    (numbers[0], numbers[1], numbers[2]) = (Some(0), Some(1), Some(1));
    let mut open = [standard(What::Input, 0); MAX_DESCRIPTORS];
    open[0] = standard(What::Input, 1);
    open[1] = standard(What::Output, 2);
    Table { numbers, open }
});

const O_ACCESS: i32 = 3;
const O_WRONLY: i32 = 1;
const O_RDWR: i32 = 2;
const O_CREAT: i32 = 0o100;
const O_EXCL: i32 = 0o200;
const O_TRUNC: i32 = 0o1000;
const O_APPEND: i32 = 0o2000;
const O_DIRECTORY: i32 = 0o200000;

pub fn fail(why: Failure) -> i32 {
    set_errno(why as i32)
}

impl Table {
    /// Gives something the lowest free number that is at least `from`.
    fn add_number(&mut self, open: usize, from: usize) -> Result<i32, Failure> {
        let free = self.numbers.iter().skip(from).position(Option::is_none);
        let number = from + free.ok_or(Failure::TooManyOpen)?;
        self.numbers[number] = Some(open);
        self.open[open].users += 1;
        Ok(number as i32)
    }

    fn add(&mut self, new: Open) -> Result<i32, Failure> {
        let free = self.open.iter().position(|open| open.users == 0);
        let free = free.ok_or(Failure::TooManyOpen)?;
        self.open[free] = Open { users: 0, ..new };
        self.add_number(free, 0)
    }

    fn index(&self, number: i32) -> Result<usize, Failure> {
        let open = usize::try_from(number).ok();
        let open = open.and_then(|number| *self.numbers.get(number)?);
        open.ok_or(Failure::NotOpen)
    }
}

/// Runs `f` on what a number stands for. `f` must not use the table again.
fn with<R>(number: i32, f: impl FnOnce(&mut Open) -> Result<R, Failure>) -> Result<R, Failure> {
    TABLE.with(|table| {
        let index = table.index(number)?;
        f(&mut table.open[index])
    })
}

pub fn is_file_open(file: usize) -> bool {
    let is_it = |open: &Open| open.users > 0 && open.what == What::File(file);
    TABLE.with(|table| table.open.iter().any(is_it))
}

pub fn open_path(path: &[u8], flags: i32) -> Result<i32, Failure> {
    let access = flags & O_ACCESS;
    let writes = matches!(access, O_WRONLY | O_RDWR);
    let what = match files::find(path)? {
        Some(_) if flags & O_CREAT != 0 && flags & O_EXCL != 0 => return Err(Failure::Exists),
        Some(Kind::Directory) if writes => return Err(Failure::IsDirectory),
        Some(Kind::Directory) => What::Directory,
        Some(Kind::File(_)) if flags & O_DIRECTORY != 0 => return Err(Failure::NotDirectory),
        Some(Kind::File(file)) => {
            if writes {
                files::prepare_to_write(file, flags & O_TRUNC != 0)?;
            }
            What::File(file)
        }
        None if flags & O_CREAT != 0 => What::File(files::create(path)?),
        None => return Err(Failure::NotFound),
    };
    let new = Open {
        what,
        position: 0,
        can_read: access != O_WRONLY,
        can_write: writes,
        appends: flags & O_APPEND != 0,
        users: 0,
    };
    TABLE.with(|table| table.add(new))
}

/// # Safety
/// `path` must be a C string that stays.
pub unsafe fn path<'a>(path: *const c_char) -> &'a [u8] {
    // SAFETY: the caller guarantees it.
    unsafe { CStr::from_ptr(path) }.to_bytes()
}

/// The mode for a new file, which may follow, makes no difference.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn open(name: *const c_char, flags: i32) -> i32 {
    // SAFETY: the caller guarantees it.
    open_path(unsafe { path(name) }, flags).unwrap_or_else(fail)
}

#[unsafe(no_mangle)]
pub extern "C" fn close(number: i32) -> i32 {
    let result = TABLE.with(|table| {
        let index = table.index(number)?;
        table.numbers[number as usize] = None;
        table.open[index].users -= 1;
        Ok(())
    });
    result.map_or_else(fail, |()| 0)
}

/// Reads from a place in the file, or from where the last one stopped.
///
/// # Safety
/// `to` must have room for `length` bytes.
unsafe fn read_at(
    number: i32,
    to: *mut u8,
    length: usize,
    at: Option<usize>,
) -> Result<usize, Failure> {
    with(number, |open| {
        if !open.can_read {
            return Err(Failure::NotOpen);
        }
        match open.what {
            What::Input => Ok(0),
            What::Output => Err(Failure::NotOpen),
            What::Directory => Err(Failure::IsDirectory),
            What::File(file) => {
                // SAFETY: the caller guarantees that there is room.
                let count = unsafe { files::read(file, at.unwrap_or(open.position), to, length) };
                if at.is_none() {
                    open.position += count;
                }
                Ok(count)
            }
        }
    })
}

/// # Safety
/// As for [`read_at`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn read(number: i32, to: *mut u8, length: usize) -> isize {
    // SAFETY: the caller guarantees it.
    let result = unsafe { read_at(number, to, length, None) };
    result.map_or_else(|why| fail(why) as isize, |count| count as isize)
}

/// # Safety
/// As for [`read_at`].
#[unsafe(no_mangle)]
unsafe extern "C" fn pread(number: i32, to: *mut u8, length: usize, offset: i64) -> isize {
    let Ok(offset) = usize::try_from(offset) else {
        return set_errno(EINVAL) as isize;
    };
    // SAFETY: the caller guarantees it.
    let result = unsafe { read_at(number, to, length, Some(offset)) };
    result.map_or_else(|why| fail(why) as isize, |count| count as isize)
}

pub fn write_bytes(number: i32, bytes: &[u8]) -> Result<(), Failure> {
    let is_output = with(number, |open| {
        if !open.can_write {
            return Err(Failure::NotOpen);
        }
        let What::File(file) = open.what else {
            return Ok(true);
        };
        if open.appends {
            open.position = files::length(file);
        }
        files::write(file, open.position, bytes)?;
        open.position += bytes.len();
        Ok(false)
    })?;
    // Not inside of `with`, because this calls the program.
    if is_output {
        output(bytes);
    }
    Ok(())
}

/// # Safety
/// `from` must have `length` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn write(number: i32, from: *const u8, length: usize) -> isize {
    let bytes = match length {
        0 => &[],
        // SAFETY: the caller guarantees it.
        _ => unsafe { slice::from_raw_parts(from, length) },
    };
    match write_bytes(number, bytes) {
        Ok(()) => length as isize,
        Err(why) => fail(why) as isize,
    }
}

const ESPIPE: i32 = 29;

#[unsafe(no_mangle)]
pub extern "C" fn lseek(number: i32, offset: i64, from: i32) -> i64 {
    let result = with(number, |open| {
        let What::File(file) = open.what else {
            return Ok(Err(ESPIPE));
        };
        let start = match from {
            0 => 0,
            1 => open.position,
            2 => files::length(file),
            _ => return Ok(Err(EINVAL)),
        };
        let place = (start as i64).checked_add(offset);
        let place = place.and_then(|place| usize::try_from(place).ok());
        Ok(place.ok_or(EINVAL).inspect(|place| open.position = *place))
    });
    match result {
        Ok(Ok(position)) => position as i64,
        Ok(Err(error)) => set_errno(error).into(),
        Err(why) => fail(why).into(),
    }
}

#[unsafe(no_mangle)]
extern "C" fn dup(number: i32) -> i32 {
    copy_number(number, 0)
}

fn copy_number(number: i32, from: usize) -> i32 {
    let result = TABLE.with(|table| {
        let index = table.index(number)?;
        table.add_number(index, from)
    });
    result.unwrap_or_else(fail)
}

/// Knows how to copy a number, and what the flags are. Programs inherit nothing, so
/// "close on exec" is always on.
#[unsafe(no_mangle)]
extern "C" fn fcntl(number: i32, command: i32, argument: u64) -> i32 {
    const F_DUPFD: i32 = 0;
    const F_GETFD: i32 = 1;
    const F_SETFD: i32 = 2;
    const F_GETFL: i32 = 3;
    const F_SETFL: i32 = 4;
    const F_DUPFD_CLOEXEC: i32 = 1030;
    const FD_CLOEXEC: i32 = 1;

    let flags = with(number, |open| {
        let access = match (open.can_read, open.can_write) {
            (true, true) => O_RDWR,
            (false, true) => O_WRONLY,
            _ => 0,
        };
        Ok(access | if open.appends { O_APPEND } else { 0 })
    });
    let flags = match flags {
        Ok(flags) => flags,
        Err(why) => return fail(why),
    };
    match command {
        F_DUPFD | F_DUPFD_CLOEXEC if argument < MAX_DESCRIPTORS as u64 => {
            copy_number(number, argument as usize)
        }
        F_GETFD => FD_CLOEXEC,
        F_SETFD => 0,
        F_GETFL => flags,
        F_SETFL => with(number, |open| {
            open.appends = argument as i32 & O_APPEND != 0;
            Ok(0)
        })
        .unwrap_or_else(fail),
        _ => set_errno(EINVAL),
    }
}

#[unsafe(no_mangle)]
extern "C" fn isatty(number: i32) -> i32 {
    const ENOTTY: i32 = 25;
    match with(number, |_| Ok(())) {
        Ok(()) => set_errno(ENOTTY),
        Err(why) => fail(why),
    };
    0
}

// What there is to know about a file.

/// `struct stat`, as on Linux.
#[repr(C)]
pub struct Stat {
    device: u64,
    number: u64,
    links: u64,
    mode: u32,
    user: u32,
    group: u32,
    padding: u32,
    special_device: u64,
    size: i64,
    block_size: i64,
    blocks: i64,
    /// When it was used, changed, and changed in any way.
    times: [i64; 6],
    unused: [i64; 3],
}

const _: () = assert!(size_of::<Stat>() == 144);

fn stat_of(what: What) -> Stat {
    const DIRECTORY: u32 = 0o040_000;
    const CHARACTERS: u32 = 0o020_000;
    const FILE: u32 = 0o100_000;
    let (mode, number, size) = match what {
        What::Input | What::Output => (CHARACTERS | 0o600, 1, 0),
        What::Directory => (DIRECTORY | 0o755, 2, 0),
        What::File(file) => {
            let writable = if files::can_change(file) { 0o200 } else { 0 };
            let number = 3 + file as u64;
            (FILE | 0o444 | writable, number, files::length(file) as i64)
        }
    };
    Stat {
        device: 1,
        number,
        links: 1,
        mode,
        user: 0,
        group: 0,
        padding: 0,
        special_device: 0,
        size,
        block_size: 4096,
        blocks: (size + 511) / 512,
        times: [0; 6],
        unused: [0; 3],
    }
}

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn fstat(number: i32, result: *mut Stat) -> i32 {
    match with(number, |open| Ok(open.what)) {
        Ok(what) => {
            // SAFETY: the caller guarantees it.
            unsafe { result.write(stat_of(what)) };
            0
        }
        Err(why) => fail(why),
    }
}

/// # Safety
/// `name` must be a C string, and `result` valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn stat(name: *const c_char, result: *mut Stat) -> i32 {
    // SAFETY: the caller guarantees it.
    let what = match files::find(unsafe { path(name) }) {
        Ok(Some(Kind::File(file))) => What::File(file),
        Ok(Some(Kind::Directory)) => What::Directory,
        Ok(None) => return fail(Failure::NotFound),
        Err(why) => return fail(why),
    };
    // SAFETY: as above.
    unsafe { result.write(stat_of(what)) };
    0
}

/// There are no links.
///
/// # Safety
/// As for [`stat`].
#[unsafe(no_mangle)]
unsafe extern "C" fn lstat(name: *const c_char, result: *mut Stat) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { stat(name, result) }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn access(name: *const c_char, mode: i32) -> i32 {
    const EXECUTE: i32 = 1;
    const WRITE: i32 = 2;
    // SAFETY: the caller guarantees it.
    match files::find(unsafe { path(name) }) {
        Ok(Some(Kind::Directory)) => 0,
        Ok(Some(Kind::File(file)))
            if mode & EXECUTE != 0 || mode & WRITE != 0 && !files::can_change(file) =>
        {
            fail(Failure::NotAllowed)
        }
        Ok(Some(Kind::File(_))) => 0,
        Ok(None) => fail(Failure::NotFound),
        Err(why) => fail(why),
    }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn eaccess(name: *const c_char, mode: i32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { access(name, mode) }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn unlink(name: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    let result = files::find(unsafe { path(name) }).and_then(|found| match found {
        None => Err(Failure::NotFound),
        Some(Kind::Directory) => Err(Failure::IsDirectory),
        Some(Kind::File(file)) if is_file_open(file) => Err(Failure::Busy),
        Some(Kind::File(file)) => files::remove(file),
    });
    result.map_or_else(fail, |()| 0)
}

/// Copies a part of a file to new memory, for `mmap`. Changes don't show up on the
/// other side.
pub fn copy_to_pages(number: i32, offset: i64, length: usize) -> Result<*mut u8, i32> {
    let offset = usize::try_from(offset).map_err(|_| EINVAL)?;
    let start = heap::zeroed_pages(length).ok_or(Failure::NoMemory as i32)?;
    // SAFETY: the new memory has room.
    match unsafe { read_at(number, start, length, Some(offset)) } {
        Ok(_) => Ok(start),
        Err(why) => {
            heap::release_pages(start, length);
            Err(why as i32)
        }
    }
}

// Directories.

/// `struct dirent`, as on Linux.
#[repr(C)]
pub struct Entry {
    number: u64,
    next: i64,
    length: u16,
    kind: u8,
    name: [u8; 256],
}

/// What a `DIR *` points to.
pub struct Listing {
    path: *mut c_char,
    next: usize,
    entry: Entry,
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn opendir(name: *const c_char) -> *mut Listing {
    // SAFETY: the caller guarantees it.
    let why = match files::find(unsafe { path(name) }) {
        Ok(Some(Kind::Directory)) => {
            let listing = malloc(size_of::<Listing>()).cast::<Listing>();
            // SAFETY: as above.
            let path = unsafe { crate::string::strdup(name) };
            if !listing.is_null() && !path.is_null() {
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
                        path,
                        next: 0,
                        entry,
                    })
                };
                return listing;
            }
            // SAFETY: nothing uses them.
            unsafe {
                free(listing.cast());
                free(path.cast());
            }
            Failure::NoMemory
        }
        Ok(Some(Kind::File(_))) => Failure::NotDirectory,
        Ok(None) => Failure::NotFound,
        Err(why) => why,
    };
    fail(why);
    null_mut()
}

/// Leaves out `.` and `..`, which it may.
///
/// # Safety
/// It must come from [`opendir`].
#[unsafe(no_mangle)]
unsafe extern "C" fn readdir(listing: *mut Listing) -> *mut Entry {
    const DIRECTORY: u8 = 4;
    const FILE: u8 = 8;
    // SAFETY: the caller guarantees it.
    let listing = unsafe { &mut *listing };
    let entry = &mut listing.entry;
    // SAFETY: it's from `strdup`.
    let path = unsafe { path(listing.path) };
    let found = files::list(path, &mut listing.next, |name, is_directory| {
        entry.name = [0; 256];
        entry.name[..name.len()].copy_from_slice(name);
        entry.kind = if is_directory { DIRECTORY } else { FILE };
    });
    if !found {
        return null_mut();
    }
    entry.number = 3 + listing.next as u64;
    entry.next = listing.next as i64;
    entry
}

/// # Safety
/// It must come from [`opendir`], and nothing may use it any more.
#[unsafe(no_mangle)]
unsafe extern "C" fn closedir(listing: *mut Listing) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe {
        free((*listing).path.cast());
        free(listing.cast());
    }
    0
}

/// There are no special files.
#[unsafe(no_mangle)]
extern "C" fn ioctl(_number: i32, _request: u64, _argument: *mut c_void) -> i32 {
    set_errno(EBADF)
}
