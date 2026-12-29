//! `stdio.h`, on top of [`crate::descriptors`].

use crate::{
    Local,
    descriptors::{self, AT_FDCWD, close, fail, name_at, open_path, write_bytes},
    files::Failure,
    heap::{free, malloc, realloc},
    lock::{self, hold},
    posix::{EINVAL, errno, output, set_errno, strerror},
    shared::private_memory,
    stdlib::abort,
};
use core::{
    ffi::{CStr, c_char, c_void},
    ptr::{self, null_mut},
    slice,
};

const EOF: i32 = -1;
const ROOM: usize = 1024;
/// How much `ungetc` can always give back, before what was read.
const SPARE: usize = 8;

/// What a `FILE *` points to.
pub struct Stream {
    number: i32,
    /// What is in the buffer: bytes that nobody asked for yet, or bytes that aren't
    /// written yet.
    start: usize,
    end: usize,
    is_writing: bool,
    /// Whether writes skip the buffer.
    is_direct: bool,
    ended: bool,
    failed: bool,
    target: Target,
    /// Another open stream, as a list of all that `fopen` made.
    next: *mut Stream,
    buffer: [u8; ROOM],
}

/// What the bytes come from and go to.
#[derive(Clone, Copy)]
enum Target {
    /// The file with the stream's number.
    File,
    /// From `open_memstream`.
    Text(Text),
    /// From `fmemopen`.
    Memory(Memory),
    /// From `fopencookie`.
    Functions(*mut c_void, Functions),
}

impl Target {
    /// # Safety
    /// `to` must have room for `length` bytes.
    unsafe fn read(&mut self, number: i32, to: *mut u8, length: usize) -> isize {
        match self {
            // SAFETY: passed on to the caller.
            Self::File => unsafe { descriptors::read(number, to, length) },
            Self::Text(_) => fail(Failure::NotOpen) as isize,
            // SAFETY: as above.
            Self::Memory(memory) => unsafe { memory.read(to, length) },
            Self::Functions(cookie, functions) => match functions.read {
                // SAFETY: as above, and the cookie is for these functions.
                Some(read) => unsafe { read(*cookie, to, length) },
                None => 0,
            },
        }
    }

    fn write(&mut self, number: i32, bytes: &[u8]) -> Result<(), Failure> {
        match self {
            Self::File => write_bytes(number, bytes),
            Self::Text(text) => text.write(bytes),
            Self::Memory(memory) => memory.write(bytes),
            Self::Functions(cookie, functions) => {
                // Without a function, they go nowhere.
                let Some(write) = functions.write else {
                    return Ok(());
                };
                let mut rest = bytes;
                while !rest.is_empty() {
                    // SAFETY: the cookie is for these functions.
                    let count = unsafe { write(*cookie, rest.as_ptr(), rest.len()) };
                    if count <= 0 {
                        return Err(Failure::Broken);
                    }
                    rest = &rest[(count as usize).min(rest.len())..];
                }
                Ok(())
            }
        }
    }

    /// Like `lseek`.
    fn seek(&mut self, number: i32, offset: i64, from: i32) -> i64 {
        let result = match self {
            Self::File => return descriptors::lseek(number, offset, from),
            Self::Text(text) => place(offset, from, text.position, text.end, MOST),
            Self::Memory(memory) => place(offset, from, memory.position, memory.end, memory.size),
            Self::Functions(cookie, functions) => {
                let Some(seek) = functions.seek else {
                    return fail(Failure::NotSupported).into();
                };
                let mut place = offset;
                // SAFETY: the cookie is for these functions.
                return match unsafe { seek(*cookie, &raw mut place, from) } {
                    0 => place,
                    _ => -1,
                };
            }
        };
        match (result, self) {
            (
                Ok(new),
                Self::Text(Text { position, .. }) | Self::Memory(Memory { position, .. }),
            ) => {
                *position = new;
                new as i64
            }
            (Err(why), _) => fail(why).into(),
            _ => -1,
        }
    }
}

/// The most that fits into memory.
const MOST: usize = isize::MAX as usize - 1;

/// Where `fseek` goes.
fn place(offset: i64, from: i32, now: usize, end: usize, most: usize) -> Result<usize, Failure> {
    let start = match from {
        0 => 0,
        1 => now,
        2 => end,
        _ => return Err(Failure::BadArgument),
    };
    let place = (start as i64).checked_add(offset);
    let place = place.and_then(|place| usize::try_from(place).ok());
    place
        .filter(|place| *place <= most)
        .ok_or(Failure::BadArgument)
}

/// `cookie_io_functions_t`.
#[derive(Clone, Copy)]
#[repr(C)]
struct Functions {
    read: Option<unsafe extern "C" fn(*mut c_void, *mut u8, usize) -> isize>,
    write: Option<unsafe extern "C" fn(*mut c_void, *const u8, usize) -> isize>,
    seek: Option<unsafe extern "C" fn(*mut c_void, *mut i64, i32) -> i32>,
    close: Option<unsafe extern "C" fn(*mut c_void) -> i32>,
}

/// Text that grows in memory. The caller has the pointers to it and its length.
#[derive(Clone, Copy)]
struct Text {
    start: *mut *mut u8,
    length: *mut usize,
    position: usize,
    /// How long it is, which the caller only learns if the position is there.
    end: usize,
    /// How much is allocated.
    room: usize,
}

impl Text {
    /// Also says how long it is, up to the position.
    fn write(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        let after = self.position.checked_add(bytes.len());
        let after = after.filter(|after| *after <= MOST);
        let after = after.ok_or(Failure::NoSpace)?;
        // SAFETY: who called `open_memstream` keeps both, and leaves them alone until
        // it closes the stream. There is room for the bytes and a zero.
        unsafe {
            if after >= self.room {
                let room = (after + 1).max(self.room.saturating_mul(2)).min(MOST + 1);
                let start = realloc((*self.start).cast(), room).cast::<u8>();
                if start.is_null() {
                    return Err(Failure::NoSpace);
                }
                // So what is skipped is zero, and what comes after the end is too.
                start.add(self.room).write_bytes(0, room - self.room);
                (*self.start, self.room) = (start, room);
            }
            (*self.start)
                .add(self.position)
                .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            *self.length = after;
        }
        self.position = after;
        self.end = self.end.max(after);
        Ok(())
    }
}

/// Memory of the caller, or its own, that can't grow.
#[derive(Clone, Copy)]
struct Memory {
    start: *mut u8,
    size: usize,
    position: usize,
    /// Reading stops there.
    end: usize,
    can_read: bool,
    can_write: bool,
    appends: bool,
    is_own: bool,
}

impl Memory {
    /// # Safety
    /// `to` must have room for `length` bytes.
    unsafe fn read(&mut self, to: *mut u8, length: usize) -> isize {
        if !self.can_read {
            return fail(Failure::NotOpen) as isize;
        }
        let count = self.end.saturating_sub(self.position).min(length);
        // SAFETY: that is before the end, and the caller guarantees the rest. It may read
        // the memory into itself.
        unsafe { self.start.add(self.position).copy_to(to, count) };
        self.position += count;
        count as isize
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        if !self.can_write {
            return Err(Failure::NotOpen);
        }
        if self.appends {
            self.position = self.end;
        }
        let count = bytes.len().min(self.size - self.position);
        // SAFETY: the position is never after the size, and whoever called `fmemopen`
        // keeps the memory until it closes the stream.
        unsafe {
            let to = self.start.add(self.position);
            bytes.as_ptr().copy_to(to, count);
            self.position += count;
            if self.position > self.end {
                self.end = self.position;
                // Text ends with a zero, if there is room.
                if self.end < self.size {
                    self.start.add(self.end).write(0);
                } else if !self.can_read {
                    self.start.add(self.size - 1).write(0);
                }
            }
        }
        match count == bytes.len() {
            true => Ok(()),
            false => Err(Failure::NoSpace),
        }
    }
}

const fn stream(number: i32) -> Stream {
    Stream {
        number,
        start: 0,
        end: 0,
        is_writing: false,
        is_direct: number < 3,
        ended: false,
        failed: false,
        target: Target::File,
        next: null_mut(),
        buffer: [0; ROOM],
    }
}

static INPUT: Local<Stream> = Local::new(stream(0));
static OUTPUT: Local<Stream> = Local::new(stream(1));
static ERRORS: Local<Stream> = Local::new(stream(2));
/// The start of the list.
static STREAMS: Local<*mut Stream> = Local::new(null_mut());

#[repr(transparent)]
pub struct Pointer(*mut Stream);

// SAFETY: there is only one thread.
unsafe impl Sync for Pointer {}

#[unsafe(no_mangle)]
static stdin: Pointer = Pointer(INPUT.0.get());
#[unsafe(no_mangle)]
static stdout: Pointer = Pointer(OUTPUT.0.get());
#[unsafe(no_mangle)]
static stderr: Pointer = Pointer(ERRORS.0.get());

impl Stream {
    /// Writes what is waiting, and forgets what was read ahead. Then the
    /// descriptor's position is the stream's.
    fn settle(&mut self) -> bool {
        let (start, end) = (self.start, self.end);
        (self.start, self.end) = (0, 0);
        if start == end {
            return true;
        }
        if !self.is_writing {
            // This fails if it can't go back, and then nothing can.
            self.seek(-((end - start) as i64), 1);
            return true;
        }
        self.write_now(start, end)
    }

    fn seek(&mut self, offset: i64, from: i32) -> i64 {
        self.target.seek(self.number, offset, from)
    }

    /// Reads past the buffer.
    ///
    /// # Safety
    /// `to` must have room for `length` bytes.
    unsafe fn read_now(&mut self, to: *mut u8, length: usize) -> isize {
        // SAFETY: passed on to the caller.
        let count = unsafe { self.target.read(self.number, to, length) };
        self.failed |= count < 0;
        self.ended |= count == 0;
        count
    }

    /// Writes a part of the buffer.
    fn write_now(&mut self, start: usize, end: usize) -> bool {
        match self.target.write(self.number, &self.buffer[start..end]) {
            Ok(()) => true,
            Err(why) => self.fail(why),
        }
    }

    fn fail(&mut self, why: Failure) -> bool {
        self.failed = true;
        fail(why);
        false
    }

    /// Returns whether all of it was written.
    fn write(&mut self, bytes: &[u8]) -> bool {
        if !self.is_writing {
            self.settle();
            self.is_writing = true;
        }
        if self.end + bytes.len() > ROOM && !self.settle() {
            return false;
        }
        if self.is_direct || bytes.len() > ROOM {
            return match self.target.write(self.number, bytes) {
                Ok(()) => true,
                Err(why) => self.fail(why),
            };
        }
        self.buffer[self.end..self.end + bytes.len()].copy_from_slice(bytes);
        self.end += bytes.len();
        true
    }

    /// Makes sure that there is something to read, unless the file ends.
    fn fill(&mut self) -> bool {
        if self.is_writing {
            self.settle();
            self.is_writing = false;
        }
        // Someone at a terminal says only once that there is no more.
        if self.start == self.end && self.ended {
            return false;
        }
        if self.start < self.end {
            return true;
        }
        let to = self.buffer[SPARE..].as_mut_ptr();
        // SAFETY: the buffer has that much room.
        let count = unsafe { self.read_now(to, ROOM - SPARE) };
        (self.start, self.end) = (SPARE, SPARE + count.max(0) as usize);
        count > 0
    }

    fn read_byte(&mut self) -> Option<u8> {
        self.fill().then(|| {
            self.start += 1;
            self.buffer[self.start - 1]
        })
    }
}

/// The flags for `open` that a mode stands for.
fn flags_of(mode: &[u8]) -> Option<i32> {
    const CREATE: i32 = 0o100;
    const EXCLUSIVE: i32 = 0o200;
    const TRUNCATE: i32 = 0o1000;
    const APPEND: i32 = 0o2000;
    let (kind, more) = mode.split_first()?;
    let flags = match kind {
        b'r' => 0,
        b'w' => 1 | CREATE | TRUNCATE,
        b'a' => 1 | CREATE | APPEND,
        _ => return None,
    };
    let exclusive = if more.contains(&b'x') { EXCLUSIVE } else { 0 };
    Some(match more.contains(&b'+') {
        true => flags & !1 | 2 | exclusive,
        false => flags | exclusive,
    })
}

/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn fopen(name: *const c_char, mode: *const c_char) -> *mut Stream {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let (name, flags) = unsafe {
        (
            name_at(AT_FDCWD, name),
            flags_of(CStr::from_ptr(mode).to_bytes()),
        )
    };
    let Some(flags) = flags else {
        set_errno(EINVAL);
        return null_mut();
    };
    match name.and_then(|name| open_path(name, flags)) {
        Ok(number) => {
            let new = make(number);
            if new.is_null() {
                close(number);
            }
            new
        }
        Err(why) => {
            fail(why);
            null_mut()
        }
    }
}

/// # Safety
/// `mode` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn fdopen(number: i32, mode: *const c_char) -> *mut Stream {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    if flags_of(unsafe { CStr::from_ptr(mode) }.to_bytes()).is_none() {
        set_errno(EINVAL);
        return null_mut();
    }
    make(number)
}

/// Opens another file in place of a stream's, under the same number. Without a name it
/// fails, because the mode of an open file can't change.
///
/// # Safety
/// `stream` must be open, and the others C strings or null.
#[unsafe(no_mangle)]
unsafe extern "C" fn freopen(
    name: *const c_char,
    mode: *const c_char,
    stream: *mut Stream,
) -> *mut Stream {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe {
        (*stream).settle();
        let flags = flags_of(CStr::from_ptr(mode).to_bytes());
        let opened = match flags {
            Some(flags) if !name.is_null() => {
                name_at(AT_FDCWD, name).and_then(|name| open_path(name, flags))
            }
            _ => {
                set_errno(EINVAL);
                fclose(stream);
                return null_mut();
            }
        };
        match opened {
            Ok(number) => {
                descriptors::dup2(number, (*stream).number);
                close(number);
                ((*stream).ended, (*stream).failed) = (false, false);
                stream
            }
            Err(why) => {
                fclose(stream);
                fail(why);
                null_mut()
            }
        }
    }
}

/// A file without a name, in this program's own memory. It's gone once it's closed.
#[unsafe(no_mangle)]
extern "C" fn tmpfile() -> *mut Stream {
    let _lock = hold();
    let number = private_memory();
    if number < 0 {
        return null_mut();
    }
    let new = make(number);
    if new.is_null() {
        close(number);
    }
    new
}

/// A stream that writes to memory. The caller frees it after closing the stream.
///
/// # Safety
/// Both must be valid until the stream is closed.
#[unsafe(no_mangle)]
unsafe extern "C" fn open_memstream(start: *mut *mut u8, length: *mut usize) -> *mut Stream {
    let _lock = hold();
    let mut text = Text {
        start,
        length,
        position: 0,
        end: 0,
        room: 0,
    };
    // SAFETY: the caller guarantees it.
    unsafe { (*start, *length) = (null_mut(), 0) };
    if text.write(&[]).is_err() {
        return null_mut();
    }
    let new = make(-1);
    if new.is_null() {
        // SAFETY: `write` just allocated it.
        unsafe { free((*start).cast()) };
    } else {
        // SAFETY: it's new.
        unsafe { (*new).target = Target::Text(text) };
    }
    new
}

/// The mode makes no difference, because the functions decide what works.
#[unsafe(no_mangle)]
extern "C" fn fopencookie(
    cookie: *mut c_void,
    _mode: *const c_char,
    functions: Functions,
) -> *mut Stream {
    let _lock = hold();
    let new = make(-1);
    if !new.is_null() {
        // SAFETY: it's new.
        unsafe { (*new).target = Target::Functions(cookie, functions) };
    }
    new
}

/// A stream for memory that already exists, or for new memory if it's null.
///
/// # Safety
/// `start` must have `size` bytes, until the stream is closed. `mode` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn fmemopen(start: *mut u8, size: usize, mode: *const c_char) -> *mut Stream {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let mode = unsafe { CStr::from_ptr(mode) }.to_bytes();
    if flags_of(mode).is_none() {
        set_errno(EINVAL);
        return null_mut();
    }
    let is_own = start.is_null();
    let start = match is_own {
        true => malloc(size.max(1)).cast::<u8>(),
        false => start,
    };
    if start.is_null() {
        return null_mut();
    }
    let both = mode.contains(&b'+');
    // SAFETY: all of it is inside.
    let end = unsafe {
        if is_own {
            start.write_bytes(0, size);
        } else if mode[0] == b'w' && size > 0 {
            start.write(0);
        }
        match mode[0] {
            b'r' => size,
            b'w' => 0,
            _ => (0..size)
                .find(|at| start.add(*at).read() == 0)
                .unwrap_or(size),
        }
    };
    let new = make(-1);
    if !new.is_null() {
        let memory = Memory {
            start,
            size,
            position: if mode[0] == b'a' { end } else { 0 },
            end,
            can_read: both || mode[0] == b'r',
            can_write: both || mode[0] != b'r',
            appends: mode[0] == b'a',
            is_own,
        };
        // SAFETY: it's new.
        unsafe { (*new).target = Target::Memory(memory) };
    } else if is_own {
        // SAFETY: it's from above.
        unsafe { free(start.cast()) };
    }
    new
}

/// Every stream has its own buffer, so only turning that off makes a difference.
///
/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn setvbuf(stream: *mut Stream, _: *mut u8, mode: i32, _: usize) -> i32 {
    let _lock = hold();
    const _IONBF: i32 = 2;
    // SAFETY: the caller guarantees it.
    let stream = unsafe { &mut *stream };
    stream.settle();
    stream.is_direct = mode == _IONBF || stream.number >= 0 && stream.number < 3;
    0
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn setbuf(stream: *mut Stream, buffer: *mut u8) {
    let _lock = hold();
    let mode = if buffer.is_null() { 2 } else { 0 };
    // SAFETY: the caller guarantees it.
    unsafe { setvbuf(stream, buffer, mode, 0) };
}

fn make(number: i32) -> *mut Stream {
    let new = malloc(size_of::<Stream>()).cast::<Stream>();
    if !new.is_null() {
        STREAMS.with(|first| {
            let next = *first;
            // SAFETY: it's new, and has the right size.
            unsafe {
                new.write(Stream {
                    next,
                    is_direct: false,
                    ..stream(number)
                })
            };
            *first = new;
        });
    }
    new
}

/// # Safety
/// Nothing may use it any more.
#[unsafe(no_mangle)]
unsafe extern "C" fn fclose(stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees that only this uses it now.
    let (settled, number, next) = unsafe { ((*stream).settle(), (*stream).number, (*stream).next) };
    // SAFETY: as above.
    let closed = match unsafe { (*stream).target } {
        Target::File => close(number),
        Target::Functions(cookie, Functions { close: Some(f), .. }) => {
            // SAFETY: the cookie is for these functions.
            unsafe { f(cookie) }
        }
        Target::Memory(memory) if memory.is_own => {
            // SAFETY: `fmemopen` allocated it, and nothing else knows it.
            unsafe { free(memory.start.cast()) };
            0
        }
        _ => 0,
    };
    let is_listed = STREAMS.with(|first| {
        let mut link: *mut *mut Stream = first;
        // SAFETY: the list has only open streams, and ends with null.
        unsafe {
            while !(*link).is_null() {
                if *link == stream {
                    *link = next;
                    return true;
                }
                link = &raw mut (**link).next;
            }
        }
        false
    });
    if is_listed {
        // SAFETY: `make` allocated it, and it's not in the list any more.
        unsafe { free(stream.cast()) };
    }
    if settled { closed } else { EOF }
}

/// # Safety
/// `stream` must be open or null, which means all of them.
#[unsafe(no_mangle)]
unsafe extern "C" fn fflush(stream: *mut Stream) -> i32 {
    let _lock = hold();
    if stream.is_null() {
        flush_all();
        return 0;
    }
    // SAFETY: the caller guarantees it.
    match unsafe { (*stream).settle() } {
        true => 0,
        false => EOF,
    }
}

pub fn flush_all() {
    let mut next = STREAMS.with(|first| *first);
    while !next.is_null() {
        // SAFETY: the list has only open streams.
        unsafe {
            (*next).settle();
            next = (*next).next;
        }
    }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn fileno(stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { (*stream).number }
}

/// # Safety
/// `stream` must be open, and `to` must have room for all of it.
#[unsafe(no_mangle)]
unsafe extern "C" fn fread(to: *mut u8, size: usize, count: usize, stream: *mut Stream) -> usize {
    let _lock = hold();
    // SAFETY: the caller guarantees that only this uses it now.
    let stream = unsafe { &mut *stream };
    let Some(length) = size.checked_mul(count).filter(|length| *length > 0) else {
        return 0;
    };
    let mut done = 0;
    while done < length {
        if stream.start == stream.end && !stream.is_writing && length - done >= ROOM {
            // SAFETY: the caller guarantees that there is room.
            let count = unsafe { stream.read_now(to.add(done), length - done) };
            if count <= 0 {
                break;
            }
            done += count as usize;
            continue;
        }
        if !stream.fill() {
            break;
        }
        let part = (stream.end - stream.start).min(length - done);
        // SAFETY: as above.
        unsafe {
            ptr::copy_nonoverlapping(stream.buffer.as_ptr().add(stream.start), to.add(done), part)
        };
        stream.start += part;
        done += part;
    }
    done / size
}

/// Returns whether all of it was written.
///
/// # Safety
/// `stream` must be open.
unsafe fn write(stream: *mut Stream, bytes: &[u8]) -> bool {
    // SAFETY: as in `fread`.
    unsafe { (*stream).write(bytes) }
}

/// # Safety
/// `stream` must be open, and `from` must have all those bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn fwrite(
    from: *const u8,
    size: usize,
    count: usize,
    stream: *mut Stream,
) -> usize {
    let _lock = hold();
    let Some(length) = size.checked_mul(count).filter(|length| *length > 0) else {
        return 0;
    };
    // SAFETY: the caller guarantees it.
    match unsafe { write(stream, slice::from_raw_parts(from, length)) } {
        true => count,
        false => 0,
    }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn fseek(stream: *mut Stream, offset: i64, from: i32) -> i32 {
    let _lock = hold();
    // SAFETY: as in `fread`.
    let stream = unsafe { &mut *stream };
    if !stream.settle() || stream.seek(offset, from) < 0 {
        return -1;
    }
    stream.ended = false;
    0
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn fseeko(stream: *mut Stream, offset: i64, from: i32) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { fseek(stream, offset, from) }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn rewind(stream: *mut Stream) {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe {
        fseek(stream, 0, 0);
        clearerr(stream);
    }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn ftell(stream: *mut Stream) -> i64 {
    let _lock = hold();
    // SAFETY: as in `fread`.
    let stream = unsafe { &mut *stream };
    if stream.is_writing {
        // Only then is it clear where the bytes go, if it's for appending.
        stream.settle();
    }
    match stream.seek(0, 1) {
        -1 => -1,
        position => position - (stream.end - stream.start) as i64,
    }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn ftello(stream: *mut Stream) -> i64 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { ftell(stream) }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn feof(stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { (*stream).ended.into() }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn ferror(stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { (*stream).failed.into() }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn clearerr(stream: *mut Stream) {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { ((*stream).ended, (*stream).failed) = (false, false) };
}

// Text.

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn fgetc(stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { (*stream).read_byte() }.map_or(EOF, i32::from)
}

/// # Safety
/// As for [`fgetc`].
#[unsafe(no_mangle)]
unsafe extern "C" fn getc(stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { fgetc(stream) }
}

/// Works at least [`SPARE`] times in a row.
///
/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn ungetc(character: i32, stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: as in `fread`.
    let stream = unsafe { &mut *stream };
    if character == EOF {
        return EOF;
    }
    if stream.is_writing {
        stream.settle();
        stream.is_writing = false;
    }
    if stream.start == stream.end {
        (stream.start, stream.end) = (SPARE, SPARE);
    }
    if stream.start == 0 {
        return EOF;
    }
    stream.start -= 1;
    stream.buffer[stream.start] = character as u8;
    stream.ended = false;
    (character as u8).into()
}

/// Reads up to the end of a line, which it keeps.
///
/// # Safety
/// `to` must have room for `size` bytes, and `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn fgets(to: *mut u8, size: i32, stream: *mut Stream) -> *mut u8 {
    let _lock = hold();
    let room = size.max(1) as usize - 1;
    let mut length = 0;
    while length < room {
        // SAFETY: the caller guarantees it.
        let Some(byte) = (unsafe { (*stream).read_byte() }) else {
            break;
        };
        // SAFETY: there is room.
        unsafe { to.add(length).write(byte) };
        length += 1;
        if byte == b'\n' {
            break;
        }
    }
    if length == 0 {
        return null_mut();
    }
    // SAFETY: at most `room`, which is inside.
    unsafe { to.add(length).write(0) };
    to
}

/// Reads up to a character, which it keeps, into memory that grows as needed.
///
/// # Safety
/// `text` must point to null or to memory from the heap with that `size`, and
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn getdelim(
    text: *mut *mut u8,
    size: *mut usize,
    until: i32,
    stream: *mut Stream,
) -> isize {
    let _lock = hold();
    let mut length = 0;
    // SAFETY: the caller guarantees all of it, and this writes nothing outside of
    // the memory.
    unsafe {
        if (*text).is_null() {
            *size = 0;
        }
        loop {
            let byte = (*stream).read_byte();
            // For the byte and the zero at the end.
            if length + 2 > *size {
                let more = (*size * 2).max(128);
                let new = realloc(*text, more);
                if new.is_null() {
                    return -1;
                }
                (*text, *size) = (new, more);
            }
            if let Some(byte) = byte {
                (*text).add(length).write(byte);
                length += 1;
            }
            if byte.is_none() || byte.map(i32::from) == Some(until) {
                (*text).add(length).write(0);
                return if length == 0 { -1 } else { length as isize };
            }
        }
    }
}

/// # Safety
/// As for [`getdelim`].
#[unsafe(no_mangle)]
unsafe extern "C" fn getline(text: *mut *mut u8, size: *mut usize, stream: *mut Stream) -> isize {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { getdelim(text, size, b'\n'.into(), stream) }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn fputc(character: i32, stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    match unsafe { write(stream, &[character as u8]) } {
        true => (character as u8).into(),
        false => EOF,
    }
}

/// # Safety
/// As for [`fputc`].
#[unsafe(no_mangle)]
unsafe extern "C" fn putc(character: i32, stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { fputc(character, stream) }
}

/// Writes to `stdout`.
fn print_all(bytes: &[u8]) -> bool {
    OUTPUT.with(|stream| stream.write(bytes))
}

/// Writes to `stderr`.
fn print_error(bytes: &[u8]) {
    ERRORS.with(|stream| stream.write(bytes));
}

#[unsafe(no_mangle)]
extern "C" fn putchar(character: i32) -> i32 {
    let _lock = hold();
    match print_all(&[character as u8]) {
        true => (character as u8).into(),
        false => EOF,
    }
}

/// Prints what the last error was.
///
/// # Safety
/// `what` must be null or a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn perror(what: *const c_char) {
    let _lock = hold();
    let error = strerror(errno());
    if !what.is_null() {
        // SAFETY: the caller guarantees it.
        print_error(unsafe { CStr::from_ptr(what) }.to_bytes());
        print_error(b": ");
    }
    // SAFETY: it's always a C string.
    print_error(unsafe { CStr::from_ptr(error) }.to_bytes());
    print_error(b"\n");
}

/// # Safety
/// `text` must be a C string, and `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn fputs(text: *const c_char, stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    match unsafe { write(stream, CStr::from_ptr(text).to_bytes()) } {
        true => 0,
        false => EOF,
    }
}

/// # Safety
/// `text` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn puts(text: *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    match print_all(unsafe { CStr::from_ptr(text) }.to_bytes()) && print_all(b"\n") {
        true => 0,
        false => EOF,
    }
}

/// Ends the program because an `assert` failed.
///
/// # Safety
/// All must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn __assert_fail(
    what: *const c_char,
    file: *const c_char,
    line: u32,
    function: *const c_char,
) -> ! {
    let mut digits = [0; 10];
    let mut start = digits.len();
    let mut left = line;
    while left > 0 {
        start -= 1;
        digits[start] = b'0' + (left % 10) as u8;
        left /= 10;
    }
    // SAFETY: the caller guarantees it.
    let [what, file, function] =
        [what, file, function].map(|text| unsafe { CStr::from_ptr(text) }.to_bytes());
    let line = &digits[start..];
    for part in [
        file,
        b":",
        line,
        b": ",
        function,
        b": assertion failed: ",
        what,
        b"\n",
    ] {
        output(part);
    }
    abort()
}

/// Every file has the same lock.
#[unsafe(no_mangle)]
extern "C" fn flockfile(_stream: *mut Stream) {
    lock::keep();
}

#[unsafe(no_mangle)]
extern "C" fn funlockfile(_stream: *mut Stream) {
    lock::let_go();
}
