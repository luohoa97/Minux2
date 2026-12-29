//! `stdio.h`. Nothing is buffered, because writing to a file only copies memory.

use crate::{
    Local,
    files::{self, Failure},
    heap::malloc,
    posix::{EBADF, EINVAL, EMFILE, output, set_errno},
    stdlib::abort,
};
use core::{
    ffi::{CStr, VaList, c_char},
    ptr::null_mut,
    slice,
};
use libc_core::{format, scan};

const EBUSY: i32 = 16;
const EOF: i32 = -1;

/// What a `FILE *` points to.
pub struct Stream {
    what: What,
    position: usize,
    can_write: bool,
    /// Writes always go to the end.
    appends: bool,
    ended: bool,
    failed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Closed,
    /// The program's output.
    Output,
    File(usize),
}

const fn stream(what: What) -> Stream {
    Stream {
        what,
        position: 0,
        can_write: matches!(what, What::Output),
        appends: false,
        ended: false,
        failed: false,
    }
}

const MAX_STREAMS: usize = 16;

static OUTPUT: Local<Stream> = Local::new(stream(What::Output));
static STREAMS: Local<[Stream; MAX_STREAMS]> =
    Local::new([const { stream(What::Closed) }; MAX_STREAMS]);

#[repr(transparent)]
pub struct Pointer(*mut Stream);

// SAFETY: there is only one thread.
unsafe impl Sync for Pointer {}

#[unsafe(no_mangle)]
static stdout: Pointer = Pointer(OUTPUT.0.get());
#[unsafe(no_mangle)]
static stderr: Pointer = Pointer(OUTPUT.0.get());

fn fail(why: Failure) -> i32 {
    set_errno(why as i32)
}

/// # Safety
/// `name` must be a C string.
unsafe fn name<'a>(name: *const c_char) -> &'a [u8] {
    // SAFETY: the caller guarantees it.
    let name = unsafe { CStr::from_ptr(name) }.to_bytes();
    name.strip_prefix(b"./").unwrap_or(name)
}

fn is_open(file: usize) -> bool {
    STREAMS.with(|streams| streams.iter().any(|s| s.what == What::File(file)))
}

/// Has the modes `r`, `w` and `a`, but not `+`.
///
/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn fopen(path: *const c_char, mode: *const c_char) -> *mut Stream {
    // SAFETY: the caller guarantees it.
    let (path, mode) = unsafe { (name(path), CStr::from_ptr(mode).to_bytes()) };
    let free = STREAMS.with(|all| all.iter().position(|s| s.what == What::Closed));
    let Some(free) = free else {
        set_errno(EMFILE);
        return null_mut();
    };
    let file = match mode {
        [b'r' | b'w' | b'a', rest @ ..] if rest.contains(&b'+') => {
            set_errno(EINVAL);
            return null_mut();
        }
        [b'r', ..] => files::find(path).ok_or(Failure::NotFound),
        [kind @ (b'w' | b'a'), ..] => files::find_for_writing(path, *kind == b'w'),
        _ => {
            set_errno(EINVAL);
            return null_mut();
        }
    };
    let file = match file {
        Ok(file) => file,
        Err(why) => {
            fail(why);
            return null_mut();
        }
    };
    STREAMS.with(|streams| {
        streams[free] = Stream {
            can_write: mode[0] != b'r',
            appends: mode[0] == b'a',
            ..stream(What::File(file))
        };
        &raw mut streams[free]
    })
}

/// # Safety
/// It must come from [`fopen`], and nothing may use it any more.
#[unsafe(no_mangle)]
unsafe extern "C" fn fclose(stream: *mut Stream) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*stream).what = What::Closed };
    0
}

#[unsafe(no_mangle)]
extern "C" fn fflush(_stream: *mut Stream) -> i32 {
    0
}

/// # Safety
/// `stream` must be open, and `to` must have room for all of it.
#[unsafe(no_mangle)]
unsafe extern "C" fn fread(to: *mut u8, size: usize, count: usize, stream: *mut Stream) -> usize {
    // SAFETY: the caller guarantees that only this uses it now.
    let stream = unsafe { &mut *stream };
    let Some(length) = size.checked_mul(count).filter(|length| *length > 0) else {
        return 0;
    };
    let file = match stream.what {
        What::File(file) if !stream.can_write => file,
        _ => {
            stream.failed = true;
            set_errno(EBADF);
            return 0;
        }
    };
    // SAFETY: the caller guarantees that there is room.
    let read = unsafe { files::read(file, stream.position, to, length) };
    stream.position += read;
    stream.ended |= read < length;
    read / size
}

/// Returns whether all of it was written.
///
/// # Safety
/// `stream` must be open.
unsafe fn write(stream: *mut Stream, bytes: &[u8]) -> bool {
    // SAFETY: as in `fread`.
    let stream = unsafe { &mut *stream };
    let file = match stream.what {
        What::Output => {
            output(bytes);
            return true;
        }
        What::File(file) if stream.can_write => file,
        _ => {
            stream.failed = true;
            set_errno(EBADF);
            return false;
        }
    };
    if stream.appends {
        stream.position = files::length(file);
    }
    match files::write(file, stream.position, bytes) {
        Ok(()) => stream.position += bytes.len(),
        Err(why) => {
            stream.failed = true;
            fail(why);
        }
    }
    !stream.failed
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
    // SAFETY: as in `fread`.
    let stream = unsafe { &mut *stream };
    let What::File(file) = stream.what else {
        return set_errno(EBADF);
    };
    let start = match from {
        0 => 0,
        1 => stream.position,
        2 => files::length(file),
        _ => return set_errno(EINVAL),
    };
    match (start as i64).checked_add(offset).map(usize::try_from) {
        Some(Ok(position)) => {
            stream.position = position;
            stream.ended = false;
            0
        }
        _ => set_errno(EINVAL),
    }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn ftell(stream: *mut Stream) -> i64 {
    // SAFETY: the caller guarantees it.
    unsafe { (*stream).position as i64 }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn feof(stream: *mut Stream) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*stream).ended.into() }
}

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn ferror(stream: *mut Stream) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*stream).failed.into() }
}

/// # Safety
/// `path` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn remove(path: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    match files::find(unsafe { name(path) }) {
        None => fail(Failure::NotFound),
        Some(file) if is_open(file) => set_errno(EBUSY),
        Some(file) => files::remove(file).map_or_else(fail, |()| 0),
    }
}

/// Replaces a file that already has the new name.
///
/// # Safety
/// Both must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn rename(from: *const c_char, to: *const c_char) -> i32 {
    // SAFETY: the caller guarantees it.
    let (from, to) = unsafe { (name(from), name(to)) };
    let Some(file) = files::find(from) else {
        return fail(Failure::NotFound);
    };
    if from == to {
        return 0;
    }
    if let Some(old) = files::find(to) {
        if is_open(old) {
            return set_errno(EBUSY);
        }
        if let Err(why) = files::remove(old) {
            return fail(why);
        }
    }
    files::rename(file, to).map_or_else(fail, |()| 0)
}

// Text.

/// # Safety
/// `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn fputc(character: i32, stream: *mut Stream) -> i32 {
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
    // SAFETY: the caller guarantees it.
    unsafe { fputc(character, stream) }
}

#[unsafe(no_mangle)]
extern "C" fn putchar(character: i32) -> i32 {
    output(&[character as u8]);
    (character as u8).into()
}

/// # Safety
/// `text` must be a C string, and `stream` must be open.
#[unsafe(no_mangle)]
unsafe extern "C" fn fputs(text: *const c_char, stream: *mut Stream) -> i32 {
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
    // SAFETY: the caller guarantees it.
    output(unsafe { CStr::from_ptr(text) }.to_bytes());
    output(b"\n");
    0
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
    // SAFETY: the caller guarantees it.
    unsafe { print(text, &mut arguments, |bytes| write(stream, bytes)) }
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vprintf(text: *const c_char, mut arguments: VaList) -> i32 {
    let write = |bytes: &[u8]| {
        output(bytes);
        true
    };
    // SAFETY: the caller guarantees it.
    unsafe { print(text, &mut arguments, write) }
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vdprintf(file: i32, text: *const c_char, arguments: VaList) -> i32 {
    if !matches!(file, 1 | 2) {
        return set_errno(EBADF);
    }
    // SAFETY: the caller guarantees it.
    unsafe { vprintf(text, arguments) }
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
    // SAFETY: the caller guarantees it.
    unsafe {
        let from = CStr::from_ptr(from).to_bytes();
        scan::scan(from, CStr::from_ptr(format), &mut arguments)
    }
}
