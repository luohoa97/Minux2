//! `stdio.h`, on top of [`crate::descriptors`].

use crate::{
    Local,
    descriptors::{self, AT_FDCWD, close, fail, name_at, open_path, write_bytes},
    files::Failure,
    heap::{free, malloc, realloc},
    lock::hold,
    posix::{EINVAL, ENOSYS, errno, output, set_errno, strerror},
    shared::private_memory,
    stdlib::abort,
};
use core::{
    ffi::{CStr, VaList, c_char, c_void},
    ptr::{self, null_mut},
    slice,
};
use libc_core::{format, scan};

const EOF: i32 = -1;
const ROOM: usize = 1024;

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

/// Where the bytes go.
#[derive(Clone, Copy)]
enum Target {
    /// To the file with the stream's number.
    File,
    /// From `open_memstream`.
    Text(Text),
    /// From `fopencookie`.
    Functions(*mut c_void, Functions),
}

impl Target {
    fn write(self, number: i32, bytes: &[u8]) -> Result<(), Failure> {
        match self {
            Self::File => write_bytes(number, bytes),
            Self::Text(text) => text.add(bytes),
            Self::Functions(cookie, functions) => {
                let write = functions.write.ok_or(Failure::NotOpen)?;
                let mut rest = bytes;
                while !rest.is_empty() {
                    // SAFETY: the cookie is for these functions.
                    let count = unsafe { write(cookie, rest.as_ptr(), rest.len()) };
                    if count <= 0 {
                        return Err(Failure::Broken);
                    }
                    rest = &rest[(count as usize).min(rest.len())..];
                }
                Ok(())
            }
        }
    }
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
}

impl Text {
    fn add(self, bytes: &[u8]) -> Result<(), Failure> {
        // SAFETY: who called `open_memstream` keeps both, and leaves them alone until
        // it closes the stream. The new room is for the bytes and a zero.
        unsafe {
            let length = *self.length;
            let start = realloc((*self.start).cast(), length + bytes.len() + 1).cast::<u8>();
            if start.is_null() {
                return Err(Failure::NoSpace);
            }
            start
                .add(length)
                .copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            start.add(length + bytes.len()).write(0);
            (*self.start, *self.length) = (start, length + bytes.len());
        }
        Ok(())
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
            descriptors::lseek(self.number, -((end - start) as i64), 1);
            return true;
        }
        self.write_now(start, end)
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
        // SAFETY: the buffer has that much room.
        let count = unsafe { descriptors::read(self.number, self.buffer.as_mut_ptr(), ROOM) };
        (self.start, self.end) = (0, count.max(0) as usize);
        self.failed |= count < 0;
        self.ended |= count == 0;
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
    let text = Text { start, length };
    // SAFETY: the caller guarantees it.
    unsafe { (*start, *length) = (null_mut(), 0) };
    if text.add(&[]).is_err() {
        return null_mut();
    }
    let new = make(-1);
    if new.is_null() {
        // SAFETY: `add` just allocated it.
        unsafe { free((*start).cast()) };
    } else {
        // SAFETY: it's new.
        unsafe { (*new).target = Target::Text(text) };
    }
    new
}

/// Only writing works.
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

/// There are no streams for the caller's memory.
#[unsafe(no_mangle)]
extern "C" fn fmemopen(_: *mut c_void, _: usize, _: *const c_char) -> *mut Stream {
    let _lock = hold();
    set_errno(ENOSYS);
    null_mut()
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
            let count = unsafe { descriptors::read(stream.number, to.add(done), length - done) };
            stream.failed |= count < 0;
            stream.ended |= count == 0;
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
    if !stream.settle() || descriptors::lseek(stream.number, offset, from) < 0 {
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
    match descriptors::lseek(stream.number, 0, 1) {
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

/// Works at least once after each read.
///
/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn ungetc(character: i32, stream: *mut Stream) -> i32 {
    let _lock = hold();
    // SAFETY: as in `fread`.
    let stream = unsafe { &mut *stream };
    if character == EOF || stream.is_writing || stream.start == 0 {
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

/// Formats text and hands it to `write`, which returns whether that worked.
///
/// # Safety
/// As for `printf` in C.
unsafe fn print(
    text: *const c_char,
    arguments: &mut VaList,
    mut write: impl FnMut(&[u8]) -> bool,
) -> i32 {
    /// Pieces are collected here, because each one can be a call to another
    /// program.
    const ROOM: usize = 256;
    let (mut buffer, mut used) = ([0; ROOM], 0);
    let (mut length, mut works) = (0_usize, true);
    let mut add = |bytes: &[u8]| {
        length += bytes.len();
        if used + bytes.len() > ROOM {
            works &= write(&buffer[..used]);
            used = 0;
        }
        match buffer.get_mut(used..used + bytes.len()) {
            Some(place) => {
                place.copy_from_slice(bytes);
                used += bytes.len();
            }
            None => works &= write(bytes),
        }
    };
    // SAFETY: the caller guarantees it.
    let result = unsafe { format::format(&mut add, CStr::from_ptr(text), arguments) };
    if used > 0 {
        works &= write(&buffer[..used]);
    }
    match result {
        Ok(()) if works => length as i32,
        Ok(()) => EOF,
        Err(_) => set_errno(EINVAL),
    }
}

// The ones without a `v` are in `float.rs`.

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vfprintf(
    stream: *mut Stream,
    text: *const c_char,
    mut arguments: VaList,
) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { print(text, &mut arguments, |bytes| write(stream, bytes)) }
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vprintf(text: *const c_char, mut arguments: VaList) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { print(text, &mut arguments, print_all) }
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vdprintf(file: i32, text: *const c_char, mut arguments: VaList) -> i32 {
    let _lock = hold();
    let write = |bytes: &[u8]| write_bytes(file, bytes).map_err(fail).is_ok();
    // SAFETY: the caller guarantees it.
    unsafe { print(text, &mut arguments, write) }
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vsnprintf(
    result: *mut u8,
    size: usize,
    text: *const c_char,
    mut arguments: VaList,
) -> i32 {
    let _lock = hold();
    // The last byte is for the zero at the end.
    let room = size.saturating_sub(1);
    let mut used = 0;
    let add = |bytes: &[u8]| {
        let fits = bytes.len().min(room - used);
        if fits > 0 {
            // SAFETY: the caller guarantees `size` bytes, which this stays inside.
            unsafe {
                result
                    .add(used)
                    .copy_from_nonoverlapping(bytes.as_ptr(), fits)
            };
        }
        used += fits;
        true
    };
    // SAFETY: the caller guarantees it.
    let length = unsafe { print(text, &mut arguments, add) };
    if size > 0 {
        // SAFETY: at most `room`, which is inside.
        unsafe { result.add(used).write(0) };
    }
    length
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vsprintf(result: *mut u8, text: *const c_char, arguments: VaList) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees that there is enough room.
    unsafe { vsnprintf(result, i32::MAX as usize, text, arguments) }
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vasprintf(
    result: *mut *mut u8,
    text: *const c_char,
    arguments: VaList,
) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it. The copy leaves the arguments for the
    // second time.
    let length = unsafe { vsnprintf(null_mut(), 0, text, arguments.clone()) };
    let Ok(size) = usize::try_from(length) else {
        return length;
    };
    let block = malloc(size + 1);
    if block.is_null() {
        return -1;
    }
    // SAFETY: as above, and the block has this size.
    unsafe {
        result.write(block);
        vsnprintf(block, size + 1, text, arguments)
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

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn sscanf(from: *const c_char, format: *const c_char, mut arguments: ...) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe {
        let from = CStr::from_ptr(from).to_bytes();
        scan::scan(from, CStr::from_ptr(format), &mut arguments)
    }
}
