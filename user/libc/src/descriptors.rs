//! `open`, `read` and so on: everything that C code has by number. That's files, but
//! also what is in [`crate::events`], [`crate::sockets`] and [`crate::shared`].

use crate::{
    Local,
    compositor::Client,
    connections::Connection,
    events::{Counter, Poller, Timer},
    files::{self, Failure, Kind, Name},
    gpu::{self, Card, Picture},
    heap,
    internet::Stream,
    lock::hold,
    picker,
    pipes::End,
    posix::{EBADF, EINVAL, output, set_errno},
    proc::{self, Report},
    processes::take_files,
    pty::{self, Master},
    service,
    shared::Memory,
    sockets::Socket,
    terminal, threads,
};
use abi::Error;
use alloc::{rc::Rc, vec::Vec};
use core::{
    cell::Cell,
    ffi::{CStr, c_char, c_void},
    slice,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};
use rt::{
    files::{END, flags, lock},
    random, sleep,
};

/// How many numbers a program can have at once, if it asks for that with `setrlimit`.
pub const MOST_DESCRIPTORS: usize = 8192;

/// How many it can have now. Most programs never need more, and the sets of `select` have
/// no room for more.
static LIMIT: AtomicUsize = AtomicUsize::new(1024);

pub fn limit() -> usize {
    LIMIT.load(Relaxed)
}

/// Whether that many are fine.
pub fn set_limit(limit: u64) -> bool {
    let fits = limit <= MOST_DESCRIPTORS as u64;
    if fits {
        LIMIT.store(limit as usize, Relaxed);
    }
    fits
}

/// What a number stands for. Copies made with `dup` share this. It closes when
/// nothing has it any more.
pub struct Open {
    pub what: What,
    pub position: Cell<usize>,
    pub can_read: bool,
    pub can_write: bool,
    /// Writes always go to the end.
    pub appends: Cell<bool>,
    /// Fails instead of waiting.
    pub is_impatient: Cell<bool>,
    /// The path that this was opened with, if it was.
    pub(crate) name: Option<Name>,
}

pub enum What {
    /// What someone types, and where the program's output goes. Without a terminal, the
    /// input is always at its end.
    Terminal,
    /// Takes everything, and has nothing.
    Null,
    /// Takes everything, and has as many random bytes as someone wants.
    Random,
    File(OwnFile),
    Directory,
    Served(ServedFile),
    Counter(Counter),
    Timer(Timer),
    Poller(Poller),
    /// Signals. There are none, so nothing ever happens here.
    Signals,
    Socket(Socket),
    /// Another program that connected to this one.
    Program(Rc<Connection>),
    Listener,
    /// Another computer.
    Stream(Stream),
    /// The compositor that this program uses.
    Client(Client),
    /// The program is a terminal, and this leads to the programs in it.
    Master(Master),
    /// The other side of a terminal that this program made, by its number. It's for programs
    /// that this one starts.
    Shell(u32),
    Memory(Rc<Memory>),
    /// The graphics card, for 3D.
    Card(Rc<Card>),
    /// What the card drew, for others to use.
    Picture(Picture),
    /// A program that this one started, by its number.
    Process(i32),
    /// A file in a private `/proc`.
    Report(Report),
    /// One end of a pipe that can lead to other programs.
    Pipe(End),
}

/// An open file in the program's own memory.
pub struct OwnFile(pub usize);

impl Drop for OwnFile {
    fn drop(&mut self) {
        files::count_open(self.0, -1);
    }
}

/// A file or directory in the file service.
pub struct ServedFile(pub rt::files::Open);

impl Drop for ServedFile {
    fn drop(&mut self) {
        service::close(self.0);
    }
}

impl Open {
    pub fn new(what: What, can_read: bool, can_write: bool) -> Self {
        Self {
            what,
            position: Cell::new(0),
            can_read,
            can_write,
            appends: Cell::new(false),
            is_impatient: Cell::new(false),
            name: None,
        }
    }
}

/// Other threads look again at what they wait for when this is gone.
struct Changed;

impl Changed {
    /// Only if using this number can change something for them. The kinds that belong to this
    /// program alone say so themselves.
    fn with(number: i32) -> Option<Self> {
        let open = get(number).ok()?;
        (crate::events::bits(&open) & threads::OUTSIDE != 0).then_some(Self)
    }
}

impl Drop for Changed {
    fn drop(&mut self) {
        threads::changed();
    }
}

/// What the numbers stand for. It grows with the highest one.
static TABLE: Local<Vec<Option<Rc<Open>>>> = Local::new(Vec::new());

/// The place of a number, which the table grows for. `None` if there is no memory for that.
fn place(table: &mut Vec<Option<Rc<Open>>>, number: usize) -> Option<&mut Option<Rc<Open>>> {
    if number >= table.len() {
        table.try_reserve(number + 1 - table.len()).ok()?;
        table.resize(number + 1, None);
    }
    table.get_mut(number)
}

/// Opens the files that this program was started with. Without any, those are the three
/// that every program has. Needs the heap.
pub fn init() -> Result<(), Error> {
    if !take_files()? {
        let terminal = Rc::new(Open::new(What::Terminal, true, true));
        (0..3).for_each(|number| put(number, terminal.clone()));
    }
    Ok(())
}

/// Gives something a number, which is only for the start.
pub fn put(number: usize, open: Rc<Open>) {
    TABLE.with(|table| {
        if let Some(place) = place(table, number) {
            *place = Some(open);
        }
    });
}

/// The files that aren't in any directory.
pub fn special(name: &Name) -> Option<What> {
    match name.get() {
        b"dev/null" => Some(What::Null),
        b"dev/random" | b"dev/urandom" => Some(What::Random),
        b"dev/tty" if terminal::is_there() => Some(What::Terminal),
        path => match pty::find(path) {
            Some(shell) => Some(What::Shell(shell)),
            None => proc::file(name).map(What::Report),
        },
    }
}

pub const O_ACCESS: i32 = 3;
const O_WRONLY: i32 = 1;
const O_RDWR: i32 = 2;
pub const O_CREAT: i32 = 0o100;
pub const O_EXCL: i32 = 0o200;
pub const O_TRUNC: i32 = 0o1000;
const O_APPEND: i32 = 0o2000;
/// The same as `SOCK_NONBLOCK`, `EFD_NONBLOCK` and so on.
pub const O_NONBLOCK: i32 = 0o4000;
const O_DIRECTORY: i32 = 0o200000;

pub fn fail(why: Failure) -> i32 {
    set_errno(why as i32)
}

/// Gives something the lowest free number that is at least `from`.
fn add_from(open: Rc<Open>, from: usize) -> Result<i32, Failure> {
    TABLE.with(|table| {
        let free = table.iter().skip(from).position(Option::is_none);
        let number = free.map_or(table.len().max(from), |free| from + free);
        if number >= limit() {
            return Err(Failure::TooManyOpen);
        }
        *place(table, number).ok_or(Failure::NoMemory)? = Some(open);
        Ok(number as i32)
    })
}

pub fn add(open: Rc<Open>) -> Result<i32, Failure> {
    add_from(open, 0)
}

/// Gives something new a number, or fails the way C functions do. `flags` can have
/// [`O_NONBLOCK`].
pub fn add_new(what: What, flags: i32) -> i32 {
    let open = Open::new(what, true, true);
    open.is_impatient.set(flags & O_NONBLOCK != 0);
    add(Rc::new(open)).unwrap_or_else(fail)
}

pub fn get(number: i32) -> Result<Rc<Open>, Failure> {
    let find = |number| TABLE.with(|table| table.get(number as usize).cloned().flatten());
    find(number).ok_or(Failure::NotOpen)
}

pub fn open_path(name: Name, flags: i32) -> Result<i32, Failure> {
    let access = flags & O_ACCESS;
    let writes = matches!(access, O_WRONLY | O_RDWR);
    let own = |file| {
        files::count_open(file, 1);
        What::File(OwnFile(file))
    };
    let special = match gpu::is_card(&name) {
        true => Some(What::Card(Card::open()?)),
        false => special(&name),
    };
    let found = match special {
        Some(_) => None,
        None => match files::find(&name)? {
            // Nobody typed the name of a file that must be new.
            None if flags & (O_EXCL | O_DIRECTORY) == 0 => {
                let how = match flags & (O_CREAT | O_TRUNC) {
                    _ if flags & O_CREAT == 0 => picker::Use::Open,
                    O_CREAT => picker::Use::Change,
                    _ => picker::Use::Replace,
                };
                match picker::file(&name, how)? {
                    true => files::find(&name)?,
                    false => None,
                }
            }
            found => found,
        },
    };
    let what = match found {
        None if let Some(What::Report(report)) = special => {
            proc::check_flags(flags)?;
            What::Report(report)
        }
        None if let Some(special) = special => special,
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
            own(file)
        }
        Some(Kind::Served(at, rest)) => {
            let access = match access {
                O_WRONLY => flags::WRITE,
                O_RDWR => flags::READ | flags::WRITE,
                _ => flags::READ,
            };
            let meanings = [
                (O_CREAT, flags::CREATE),
                (O_EXCL, flags::EXCLUSIVE),
                (O_DIRECTORY, flags::DIRECTORY),
                (O_TRUNC, if writes { flags::TRUNCATE } else { 0 }),
            ];
            let set = meanings.iter().filter(|(flag, _)| flags & flag != 0);
            let flags = set.fold(access, |all, (_, meaning)| all | meaning);
            let open = service::with(|files| files.open(at, rest.get(), flags))?;
            What::Served(ServedFile(open))
        }
        None if flags & O_CREAT != 0 => own(files::create(name, flags & O_EXCL != 0)?),
        None => return Err(Failure::NotFound),
    };
    let mut new = Open::new(what, access != O_WRONLY, writes);
    new.name = Some(name);
    new.appends.set(flags & O_APPEND != 0);
    add(Rc::new(new))
}

/// # Safety
/// `path` must be a C string that stays.
pub unsafe fn path<'a>(path: *const c_char) -> &'a [u8] {
    // SAFETY: the caller guarantees it.
    unsafe { CStr::from_ptr(path) }.to_bytes()
}

/// Stands for the current directory, where the number of an open one could be.
pub const AT_FDCWD: i32 = -100;

/// Where a path leads from an open directory.
///
/// # Safety
/// `name` must be a C string.
pub unsafe fn name_at(directory: i32, name: *const c_char) -> Result<Name, Failure> {
    // SAFETY: the caller guarantees it.
    let path = unsafe { path(name) };
    if directory == AT_FDCWD || path.starts_with(b"/") {
        return Name::new(path);
    }
    get(directory)?
        .name
        .ok_or(Failure::NotDirectory)?
        .join(path)
}

/// The mode for a new file, which may follow, makes no difference.
///
/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn open(name: *const c_char, flags: i32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { openat(AT_FDCWD, name, flags) }
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn openat(directory: i32, name: *const c_char, flags: i32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let name = unsafe { name_at(directory, name) };
    name.and_then(|name| open_path(name, flags))
        .unwrap_or_else(fail)
}

/// The flags could only ask for what every new file has, or for nothing that matters here.
///
/// # Safety
/// As for [`mkstemp`].
#[unsafe(no_mangle)]
unsafe extern "C" fn mkostemp(name: *mut c_char, _flags: i32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { mkstemp(name) }
}

/// Makes a new file, with letters in place of the six X at the end of the name.
///
/// # Safety
/// `name` must be a C string that nothing else uses.
#[unsafe(no_mangle)]
unsafe extern "C" fn mkstemp(name: *mut c_char) -> i32 {
    let _lock = hold();
    static NEXT: Local<u64> = Local::new(0);
    // SAFETY: the caller guarantees it.
    let length = unsafe { CStr::from_ptr(name) }.count_bytes();
    // SAFETY: as above, and nothing else refers to it.
    let bytes = unsafe { core::slice::from_raw_parts_mut(name.cast::<u8>(), length) };
    let Some(place) = bytes.last_chunk_mut::<6>().filter(|end| *end == b"XXXXXX") else {
        return fail(Failure::BadArgument);
    };
    // Only programs that share a directory could take the same name.
    for _ in 0..1000 {
        let mut number = NEXT.with(|next| {
            *next += 1;
            *next + rt::clock() * 1000
        });
        for byte in &mut *place {
            *byte = b'a' + (number % 26) as u8;
            number /= 26;
        }
        // SAFETY: it's still a C string.
        let open = unsafe { name_at(AT_FDCWD, name) }
            .and_then(|name| open_path(name, O_RDWR | O_CREAT | O_EXCL));
        match open {
            Ok(number) => return number,
            Err(Failure::Exists) => {}
            Err(why) => return fail(why),
        }
    }
    fail(Failure::Exists)
}

#[unsafe(no_mangle)]
pub extern "C" fn close(number: i32) -> i32 {
    let _lock = hold();
    let _changed = Changed::with(number);
    let old = TABLE.with(|table| table.get_mut(number as usize).and_then(Option::take));
    // What it stood for may close here, outside of the table.
    old.map_or_else(|| fail(Failure::NotOpen), |_| 0)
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
    let open = get(number)?;
    if !open.can_read {
        return Err(Failure::NotOpen);
    }
    if length == 0 {
        return Ok(0);
    }
    let from = at.unwrap_or(open.position.get());
    // SAFETY: the caller guarantees that there is room. Whether C code ever wrote to
    // it, the compiler can't know.
    let bytes = || unsafe { slice::from_raw_parts_mut(to, length) };
    let count = match &open.what {
        What::Terminal => return terminal::read(&open, bytes()),
        What::Null => return Ok(0),
        What::Random => {
            random::fill(bytes()).map_err(|_| Failure::Broken)?;
            return Ok(length);
        }
        What::Directory => return Err(Failure::IsDirectory),
        // SAFETY: the caller guarantees that there is room.
        What::File(file) => unsafe { files::read(file.0, from, to, length) },
        What::Served(file) => service::with(|files| files.read(file.0, from as u64, bytes()))?,
        What::Memory(memory) => memory.read(from, bytes()),
        What::Report(report) => report.read(from, bytes())?,
        _ if at.is_some() => return Err(Failure::NotSeekable),
        What::Pipe(end) => return end.read(&open, bytes()),
        What::Counter(counter) => return counter.read(&open, bytes()),
        What::Timer(timer) => return timer.read(&open, bytes()),
        What::Socket(socket) => return socket.read(&open, bytes()),
        What::Program(program) => return Ok(program.receive(&mut [bytes()])?.0),
        What::Stream(stream) => return stream.read(&open, bytes(), true),
        What::Client(client) => {
            let is_impatient = open.is_impatient.get();
            return Ok(client.receive(&open, &mut [bytes()], is_impatient)?.0);
        }
        What::Master(master) => return master.read(&open, bytes()),
        What::Signals => return Err(Failure::TryAgain),
        What::Poller(_)
        | What::Listener
        | What::Process(_)
        | What::Card(_)
        | What::Picture(_)
        | What::Shell(_) => {
            return Err(Failure::BadArgument);
        }
    };
    if at.is_none() {
        open.position.set(from + count);
    }
    Ok(count)
}

/// # Safety
/// As for [`read_at`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn read(number: i32, to: *mut u8, length: usize) -> isize {
    let _lock = hold();
    let _changed = Changed::with(number);
    // SAFETY: the caller guarantees it.
    let result = unsafe { read_at(number, to, length, None) };
    result.map_or_else(|why| fail(why) as isize, |count| count as isize)
}

/// # Safety
/// As for [`read_at`].
#[unsafe(no_mangle)]
unsafe extern "C" fn pread(number: i32, to: *mut u8, length: usize, offset: i64) -> isize {
    let _lock = hold();
    let Ok(offset) = usize::try_from(offset) else {
        return set_errno(EINVAL) as isize;
    };
    // SAFETY: the caller guarantees it.
    let result = unsafe { read_at(number, to, length, Some(offset)) };
    result.map_or_else(|why| fail(why) as isize, |count| count as isize)
}

/// Writes all of it, or fails.
pub fn write_bytes(number: i32, mut bytes: &[u8]) -> Result<(), Failure> {
    while !bytes.is_empty() {
        match write_some(number, bytes)? {
            0 => return Err(Failure::NoSpace),
            count => bytes = &bytes[count..],
        }
    }
    Ok(())
}

/// Leaves the place where the next `write` goes as it was.
///
/// # Safety
/// `from` must have `length` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn pwrite(number: i32, from: *const u8, length: usize, offset: i64) -> isize {
    let _lock = hold();
    let Ok(offset) = usize::try_from(offset) else {
        return set_errno(EINVAL) as isize;
    };
    let open = match get(number) {
        Ok(open) => open,
        Err(why) => return fail(why) as isize,
    };
    if !matches!(open.what, What::File(_) | What::Served(_) | What::Memory(_)) {
        return fail(Failure::NotSeekable) as isize;
    }
    let before = open.position.replace(offset);
    // SAFETY: the caller guarantees it.
    let result = unsafe { write(number, from, length) };
    open.position.set(before);
    result
}

/// Returns how many bytes it wrote. That's less if there is no more room.
fn write_some(number: i32, bytes: &[u8]) -> Result<usize, Failure> {
    let open = get(number)?;
    if !open.can_write {
        return Err(Failure::NotOpen);
    }
    if bytes.is_empty() {
        return Ok(0);
    }
    write_to(&open, bytes)
}

/// Writes everything, for Rust code.
pub fn print(number: i32, mut bytes: &[u8]) -> Result<(), Failure> {
    let _lock = hold();
    let _changed = Changed::with(number);
    while !bytes.is_empty() {
        bytes = &bytes[write_some(number, bytes)?..];
    }
    Ok(())
}

/// The same for something that can be written to, with at least one byte.
pub fn write_to(open: &Open, bytes: &[u8]) -> Result<usize, Failure> {
    let position = &open.position;
    match &open.what {
        What::Terminal => {
            output(bytes);
            Ok(bytes.len())
        }
        What::Null | What::Random => Ok(bytes.len()),
        What::Pipe(end) => end.write(open, bytes),
        What::File(file) => {
            if open.appends.get() {
                position.set(files::length(file.0));
            }
            files::write(file.0, position.get(), bytes)?;
            position.set(position.get() + bytes.len());
            Ok(bytes.len())
        }
        What::Served(file) => {
            let at = match open.appends.get() {
                true => END,
                false => position.get() as u64,
            };
            let (count, end) = service::with(|files| files.write(file.0, at, bytes))?;
            position.set(end as usize);
            Ok(count)
        }
        What::Memory(memory) => {
            let count = memory.write(position.get(), bytes)?;
            position.set(position.get() + count);
            Ok(count)
        }
        What::Counter(counter) => counter.write(open, bytes),
        What::Socket(socket) => socket.write(open, bytes),
        What::Program(program) => program.send(&[bytes], &[]),
        What::Stream(stream) => stream.write(open, bytes, true),
        What::Client(client) => client.send(open, &[bytes], &[], open.is_impatient.get()),
        What::Master(master) => master.write(open, bytes),
        _ => Err(Failure::BadArgument),
    }
}

/// # Safety
/// `from` must have `length` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn write(number: i32, from: *const u8, length: usize) -> isize {
    let _lock = hold();
    let _changed = Changed::with(number);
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

/// `struct iovec`, a piece of memory.
#[repr(C)]
struct Piece {
    start: *const u8,
    length: usize,
}

/// # Safety
/// There must be `count` pieces, and each must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn writev(number: i32, pieces: *const Piece, count: i32) -> isize {
    let _lock = hold();
    let mut total = 0;
    for i in 0..count.max(0) as usize {
        // SAFETY: the caller guarantees it.
        let (length, done) = unsafe {
            let Piece { start, length } = *pieces.add(i);
            (length, write(number, start, length))
        };
        match usize::try_from(done) {
            Err(_) if total == 0 => return -1,
            Err(_) => break,
            Ok(done) => total += done as isize,
        }
        if done as usize != length {
            break;
        }
    }
    total
}

/// Whether there is a place in it to read or write next, so that [`size`] works.
fn has_size(open: &Open) -> bool {
    matches!(
        open.what,
        What::File(_) | What::Served(_) | What::Memory(_) | What::Report(_)
    )
}

/// Fails for what has no size.
fn size(open: &Open) -> Result<usize, Failure> {
    match &open.what {
        What::File(file) => Ok(files::length(file.0)),
        What::Served(file) => Ok(service::with(|files| files.status(file.0, b""))?.size as usize),
        What::Memory(memory) => Ok(memory.size()),
        What::Picture(picture) => Ok(picture.size() as usize),
        _ => Err(Failure::NotSeekable),
    }
}

/// Cuts the file off, or adds zeros.
#[unsafe(no_mangle)]
extern "C" fn ftruncate(number: i32, size: i64) -> i32 {
    let _lock = hold();
    let Ok(size) = usize::try_from(size) else {
        return set_errno(EINVAL);
    };
    let result = get(number).and_then(|open| match &open.what {
        _ if !open.can_write => Err(Failure::BadArgument),
        What::File(file) => files::resize(file.0, size),
        What::Served(file) => service::with(|files| files.resize(file.0, size as u64)),
        What::Memory(memory) => memory.resize(size),
        _ => Err(Failure::BadArgument),
    });
    result.map_or_else(fail, |()| 0)
}

/// Makes a file at least this long. Returns the error instead of setting `errno`.
#[unsafe(no_mangle)]
extern "C" fn posix_fallocate(number: i32, offset: i64, length: i64) -> i32 {
    let _lock = hold();
    let Some(end) = offset
        .checked_add(length)
        .filter(|_| offset >= 0 && length > 0)
    else {
        return EINVAL;
    };
    match get(number).and_then(|open| size(&open)) {
        Ok(size) if size as i64 >= end => 0,
        Ok(_) if ftruncate(number, end) == 0 => 0,
        Ok(_) => Failure::NoSpace as i32,
        Err(why) => why as i32,
    }
}

/// Waits until the disk has everything, from this file and all others.
#[unsafe(no_mangle)]
extern "C" fn fsync(number: i32) -> i32 {
    let _lock = hold();
    let result = get(number).and_then(|open| match &open.what {
        What::Served(file) => service::with(|files| files.save(file.0)),
        _ => Ok(()),
    });
    result.map_or_else(fail, |()| 0)
}

/// Always gets the lock. No other program can see files that are only in this one's
/// memory, and the locks of the file service belong to programs, as those of `fcntl` do.
#[unsafe(no_mangle)]
extern "C" fn flock(number: i32, _operation: i32) -> i32 {
    let _lock = hold();
    get(number).map_or_else(fail, |_| 0)
}

#[unsafe(no_mangle)]
pub extern "C" fn lseek(number: i32, offset: i64, from: i32) -> i64 {
    let _lock = hold();
    let place = || {
        let open = get(number)?;
        // Asking for a size can take a call, and C code goes to known places all the time.
        let start = match from {
            0 | 1 if !has_size(&open) => return Err(Failure::NotSeekable),
            0 => 0,
            1 => open.position.get(),
            2 => size(&open)?,
            _ => return Err(Failure::BadArgument),
        };
        let place = (start as i64).checked_add(offset);
        let place = place.and_then(|place| usize::try_from(place).ok());
        open.position.set(place.ok_or(Failure::BadArgument)?);
        Ok(open.position.get() as i64)
    };
    place().unwrap_or_else(|why| fail(why).into())
}

#[unsafe(no_mangle)]
extern "C" fn dup(number: i32) -> i32 {
    let _lock = hold();
    copy_number(number, 0)
}

/// Makes `new` stand for the same as `number`, and closes what it was before.
#[unsafe(no_mangle)]
pub extern "C" fn dup2(number: i32, new: i32) -> i32 {
    let _lock = hold();
    let _changed = Changed;
    let open = match get(number) {
        Ok(_) if !(0..limit() as i32).contains(&new) => return fail(Failure::NotOpen),
        Ok(open) => open,
        Err(why) => return fail(why),
    };
    // The old one may close here, outside of the table.
    let old = TABLE.with(|table| Some(place(table, new as usize)?.replace(open)));
    match old {
        Some(_) => new,
        None => fail(Failure::NoMemory),
    }
}

fn copy_number(number: i32, from: usize) -> i32 {
    let result = get(number).and_then(|open| add_from(open, from));
    result.unwrap_or_else(fail)
}

/// Knows how to copy a number, and what the flags are. Programs inherit nothing, so
/// "close on exec" is always on.
#[unsafe(no_mangle)]
extern "C" fn fcntl(number: i32, command: i32, argument: u64) -> i32 {
    if matches!(command, F_GETLK | F_SETLK | F_SETLKW) {
        // SAFETY: the caller guarantees that it's one of these.
        let wanted = unsafe { &mut *(argument as *mut FileLock) };
        return lock_file(number, command, wanted).unwrap_or_else(set_errno);
    }
    let _lock = hold();
    const F_DUPFD: i32 = 0;
    const F_GETFD: i32 = 1;
    const F_SETFD: i32 = 2;
    const F_GETFL: i32 = 3;
    const F_SETFL: i32 = 4;
    const F_DUPFD_CLOEXEC: i32 = 1030;
    const F_ADD_SEALS: i32 = 1033;
    const F_GET_SEALS: i32 = 1034;
    const FD_CLOEXEC: i32 = 1;

    let open = match get(number) {
        Ok(open) => open,
        Err(why) => return fail(why),
    };
    match command {
        F_DUPFD | F_DUPFD_CLOEXEC if argument < limit() as u64 => {
            copy_number(number, argument as usize)
        }
        F_GETFD => FD_CLOEXEC,
        F_SETFD => 0,
        F_GETFL => {
            let access = match (open.can_read, open.can_write) {
                (true, true) => O_RDWR,
                (false, true) => O_WRONLY,
                _ => 0,
            };
            let set = |is_set: &Cell<bool>, flag| if is_set.get() { flag } else { 0 };
            access | set(&open.appends, O_APPEND) | set(&open.is_impatient, O_NONBLOCK)
        }
        F_SETFL => {
            open.appends.set(argument as i32 & O_APPEND != 0);
            open.is_impatient.set(argument as i32 & O_NONBLOCK != 0);
            0
        }
        F_ADD_SEALS | F_GET_SEALS if let What::Memory(memory) = &open.what => {
            if command == F_GET_SEALS {
                return memory.seals();
            }
            memory.add_seals(argument as i32).map_or_else(fail, |()| 0)
        }
        _ => set_errno(EINVAL),
    }
}

const F_GETLK: i32 = 5;
const F_SETLK: i32 = 6;
const F_SETLKW: i32 = 7;

/// `struct flock`.
#[repr(C)]
struct FileLock {
    kind: i16,
    from: i16,
    start: i64,
    /// 0 is up to the end, however long the file gets.
    length: i64,
    process: i32,
}

/// Locks a part of a file, as other programs see it. This one never stops itself.
fn lock_file(number: i32, command: i32, wanted: &mut FileLock) -> Result<i32, i32> {
    const F_RDLCK: i16 = 0;
    const F_WRLCK: i16 = 1;
    const F_UNLCK: i16 = 2;
    /// How long to wait at most until it asks again, in milliseconds.
    const LONGEST: u64 = 50;

    let kind = match wanted.kind {
        F_RDLCK => lock::READ,
        F_WRLCK => lock::WRITE,
        F_UNLCK if command != F_GETLK => lock::NONE,
        _ => return Err(EINVAL),
    };
    let part = || {
        let open = get(number)?;
        let from = match wanted.from {
            0 => 0,
            1 => open.position.get(),
            2 => size(&open)?,
            _ => return Err(Failure::BadArgument),
        };
        let place = (from as i64).checked_add(wanted.start);
        let place = place.filter(|p| *p >= 0).ok_or(Failure::BadArgument)?;
        let other = place.checked_add(wanted.length);
        let other = other.filter(|o| *o >= 0).ok_or(Failure::BadArgument)?;
        Ok(match wanted.length {
            0 => (place as u64, u64::MAX),
            _ => (place.min(other) as u64, place.max(other) as u64),
        })
    };
    let mut wait = 1;
    loop {
        // Other threads go on while this one waits.
        let stopped = {
            let _lock = hold();
            let part = part().map_err(|why| why as i32)?;
            let open = get(number).map_err(|why| why as i32)?;
            match &open.what {
                What::Served(file) => {
                    let kind = if command == F_GETLK {
                        kind | lock::ASK
                    } else {
                        kind
                    };
                    service::with(|files| files.lock(file.0, part, kind)).map_err(|why| {
                        const ENOLCK: i32 = 37;
                        match why {
                            Failure::NoSpace => ENOLCK,
                            Failure::NotAllowed => EBADF,
                            why => why as i32,
                        }
                    })?
                }
                // Nobody else has these.
                What::File(_) | What::Memory(_) => None,
                _ => return Err(EINVAL),
            }
        };
        match (stopped, command) {
            (None, F_GETLK) => wanted.kind = F_UNLCK,
            (None, _) => {}
            (Some(kind), F_GETLK) => {
                wanted.kind = if kind == lock::WRITE {
                    F_WRLCK
                } else {
                    F_RDLCK
                };
                // Programs don't learn about each other.
                wanted.process = -1;
            }
            (Some(_), F_SETLK) => return Err(threads::EAGAIN),
            (Some(_), _) => {
                sleep(wait);
                wait = (wait * 2).min(LONGEST);
                continue;
            }
        }
        return Ok(0);
    }
}

/// Whether it's a side of a terminal that this program made.
fn is_own_terminal(open: &Open) -> bool {
    matches!(open.what, What::Master(_) | What::Shell(_))
}

pub fn is_terminal_number(number: i32) -> bool {
    get(number).is_ok_and(|open| is_terminal(&open))
}

pub fn is_terminal(open: &Open) -> bool {
    matches!(open.what, What::Terminal) && terminal::is_there()
}

#[unsafe(no_mangle)]
extern "C" fn isatty(number: i32) -> i32 {
    let _lock = hold();
    match get(number) {
        Ok(open) if is_terminal(&open) || is_own_terminal(&open) => return 1,
        Ok(_) => fail(Failure::NotTerminal),
        Err(why) => fail(why),
    };
    0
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

/// There are no special files, except for the terminal.
///
/// How many bytes can be read right away.
const FIONREAD: u64 = 0x541b;

/// # Safety
/// `argument` must be valid for what the request writes.
#[unsafe(no_mangle)]
unsafe extern "C" fn ioctl(number: i32, request: u64, argument: *mut c_void) -> i32 {
    let _lock = hold();
    match get(number) {
        // SAFETY: the caller guarantees it.
        Ok(open) if is_terminal(&open) => unsafe { terminal::control(request, argument) },
        Ok(open) => match &open.what {
            // SAFETY: as above.
            What::Master(master) => unsafe { master.control(request, argument) },
            // SAFETY: as above.
            What::Shell(number) => unsafe { pty::control(*number, request, argument) },
            What::Pipe(end) if request == FIONREAD => {
                // SAFETY: as above.
                unsafe { argument.cast::<i32>().write(end.waiting() as i32) };
                0
            }
            What::Socket(socket) if request == FIONREAD => {
                // SAFETY: as above.
                unsafe { argument.cast::<i32>().write(socket.waiting() as i32) };
                0
            }
            // SAFETY: as above.
            What::Card(card) => match unsafe { card.control(request, argument.cast()) } {
                Ok(()) => 0,
                Err(why) => fail(why),
            },
            _ => set_errno(Failure::NotTerminal as i32),
        },
        _ => set_errno(EBADF),
    }
}
