//! `open`, `read`, `stat` and so on: files by number, and everything about them
//! that isn't kept in the file itself. [`crate::files`] has the files.

use crate::{
    Local,
    files::{self, Failure, Kind},
    heap::{self, free, malloc},
    posix::{EBADF, EINVAL, output, set_errno},
    service,
};
use abi::rights;
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::null_mut,
    slice,
};
use rt::files::{END, MAX_NAME, Status, entry, flags};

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
    /// A file or directory in the file service.
    Served(rt::files::Open),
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
        Some(Kind::File(_) | Kind::Directory) if flags & O_CREAT != 0 && flags & O_EXCL != 0 => {
            return Err(Failure::Exists);
        }
        Some(Kind::Directory) if writes => return Err(Failure::IsDirectory),
        Some(Kind::Directory) => What::Directory,
        Some(Kind::File(_)) if flags & O_DIRECTORY != 0 => return Err(Failure::NotDirectory),
        Some(Kind::File(file)) => {
            if writes {
                files::prepare_to_write(file, flags & O_TRUNC != 0)?;
            }
            What::File(file)
        }
        Some(Kind::Served(at, rest)) => {
            let set = |flag, meaning| if flags & flag != 0 { meaning } else { 0 };
            let access = match access {
                O_WRONLY => flags::WRITE,
                O_RDWR => flags::READ | flags::WRITE,
                _ => flags::READ,
            };
            let flags = access
                | set(O_CREAT, flags::CREATE)
                | set(O_EXCL, flags::EXCLUSIVE)
                | set(O_DIRECTORY, flags::DIRECTORY)
                | if writes {
                    set(O_TRUNC, flags::TRUNCATE)
                } else {
                    0
                };
            What::Served(service::with(|files| files.open(at, rest.get(), flags))?)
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
    let result = TABLE.with(|table| table.add(new));
    if let (Err(_), What::Served(open)) = (result, what) {
        service::close(open);
    }
    result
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
        let open = &mut table.open[index];
        open.users -= 1;
        Ok(*open)
    });
    match result {
        Ok(Open {
            what: What::Served(open),
            users: 0,
            ..
        }) => service::close(open),
        Ok(_) => {}
        Err(why) => return fail(why),
    }
    0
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
            What::Served(_) if length == 0 => Ok(0),
            What::Served(file) => {
                let from = at.unwrap_or(open.position) as u64;
                // SAFETY: the caller guarantees that there is room. Whether C code
                // ever wrote to it, the compiler can't know.
                let to = unsafe { slice::from_raw_parts_mut(to, length) };
                let count = service::with(|files| files.read(file, from, to))?;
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

/// Writes all of it, or fails.
pub fn write_bytes(number: i32, bytes: &[u8]) -> Result<(), Failure> {
    match write_some(number, bytes)? {
        count if count == bytes.len() => Ok(()),
        _ => Err(Failure::NoSpace),
    }
}

/// Returns how many bytes it wrote. That's less if there is no more room.
fn write_some(number: i32, bytes: &[u8]) -> Result<usize, Failure> {
    let written = with(number, |open| {
        if !open.can_write {
            return Err(Failure::NotOpen);
        }
        match open.what {
            What::File(file) => {
                if open.appends {
                    open.position = files::length(file);
                }
                files::write(file, open.position, bytes)?;
                open.position += bytes.len();
                Ok(Some(bytes.len()))
            }
            What::Served(_) if bytes.is_empty() => Ok(Some(0)),
            What::Served(file) => {
                let at = if open.appends {
                    END
                } else {
                    open.position as u64
                };
                let (count, end) = service::with(|files| files.write(file, at, bytes))?;
                open.position = end as usize;
                Ok(Some(count))
            }
            _ => Ok(None),
        }
    })?;
    // Not inside of `with`, because this calls the program.
    Ok(written.unwrap_or_else(|| {
        output(bytes);
        bytes.len()
    }))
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
    match write_some(number, bytes) {
        Ok(count) => count as isize,
        Err(why) => fail(why) as isize,
    }
}

const ESPIPE: i32 = 29;

fn size_of_file(what: What) -> Result<u64, Failure> {
    match what {
        What::File(file) => Ok(files::length(file) as u64),
        What::Served(open) => Ok(service::with(|files| files.status(open, b""))?.size),
        _ => Ok(0),
    }
}

/// Cuts the file off, or adds zeros.
#[unsafe(no_mangle)]
extern "C" fn ftruncate(number: i32, size: i64) -> i32 {
    let Ok(size) = usize::try_from(size) else {
        return set_errno(EINVAL);
    };
    let result = with(number, |open| match open.what {
        _ if !open.can_write => Err(Failure::BadArgument),
        What::File(file) => files::resize(file, size),
        What::Served(file) => service::with(|files| files.resize(file, size as u64)),
        _ => Err(Failure::BadArgument),
    });
    result.map_or_else(fail, |()| 0)
}

/// The service has everything as soon as a write is done.
#[unsafe(no_mangle)]
extern "C" fn fsync(number: i32) -> i32 {
    with(number, |_| Ok(0)).unwrap_or_else(fail)
}

#[unsafe(no_mangle)]
pub extern "C" fn lseek(number: i32, offset: i64, from: i32) -> i64 {
    let result = with(number, |open| {
        let start = match from {
            _ if !matches!(open.what, What::File(_) | What::Served(_)) => return Ok(Err(ESPIPE)),
            0 => 0,
            1 => open.position,
            2 => size_of_file(open.what)? as usize,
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

const DIRECTORY: u32 = 0o040_000;
const CHARACTERS: u32 = 0o020_000;
const FILE: u32 = 0o100_000;

fn stat_of(what: What) -> Result<Stat, Failure> {
    let status = match what {
        What::Input | What::Output => return Ok(new_stat(CHARACTERS | 0o600, 1, 0, 0)),
        // The service counts from 1, so these are different.
        What::Directory => return Ok(new_stat(DIRECTORY | 0o555, 1 << 32, 0, 0)),
        What::File(file) => {
            let writable = if files::can_change(file) { 0o200 } else { 0 };
            let number = (1 << 32) + 1 + file as u64;
            let size = files::length(file) as u64;
            return Ok(new_stat(FILE | 0o444 | writable, number, size, 0));
        }
        What::Served(open) => service::with(|files| files.status(open, b""))?,
    };
    Ok(stat_of_status(status))
}

/// The mode has what this program may do, not what others may.
fn stat_of_status(status: Status) -> Stat {
    let mode = if status.is_directory {
        DIRECTORY | 0o111
    } else {
        FILE
    };
    let allows = |right, bits| if status.rights & right != 0 { bits } else { 0 };
    let mode = mode | allows(rights::READ, 0o444) | allows(rights::WRITE, 0o200);
    new_stat(mode, status.number, status.size, status.modified)
}

fn new_stat(mode: u32, number: u64, size: u64, modified: u64) -> Stat {
    let size = size as i64;
    let seconds = (modified / 1000) as i64;
    let nanoseconds = (modified % 1000 * 1_000_000) as i64;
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
        times: [
            seconds,
            nanoseconds,
            seconds,
            nanoseconds,
            seconds,
            nanoseconds,
        ],
        unused: [0; 3],
    }
}

/// # Safety
/// `result` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn fstat(number: i32, result: *mut Stat) -> i32 {
    match with(number, |open| stat_of(open.what)) {
        Ok(about) => {
            // SAFETY: the caller guarantees it.
            unsafe { result.write(about) };
            0
        }
        Err(why) => fail(why),
    }
}

fn stat_path(path: &[u8]) -> Result<Stat, Failure> {
    match files::find(path)? {
        Some(Kind::File(file)) => stat_of(What::File(file)),
        Some(Kind::Directory) => stat_of(What::Directory),
        Some(Kind::Served(at, rest)) => {
            service::with(|files| files.status(at, rest.get())).map(stat_of_status)
        }
        None => Err(Failure::NotFound),
    }
}

/// # Safety
/// `name` must be a C string, and `result` valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn stat(name: *const c_char, result: *mut Stat) -> i32 {
    // SAFETY: the caller guarantees it.
    match stat_path(unsafe { path(name) }) {
        Ok(about) => {
            // SAFETY: as above.
            unsafe { result.write(about) };
            0
        }
        Err(why) => fail(why),
    }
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
    // SAFETY: the caller guarantees it.
    match stat_path(unsafe { path(name) }) {
        // Both have the same three bits.
        Ok(about) if mode as u32 & !(about.mode >> 6) & 7 != 0 => fail(Failure::NotAllowed),
        Ok(_) => 0,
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

/// There are no special files.
#[unsafe(no_mangle)]
extern "C" fn ioctl(_number: i32, _request: u64, _argument: *mut c_void) -> i32 {
    set_errno(EBADF)
}
