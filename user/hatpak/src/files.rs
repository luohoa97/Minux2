//! Files, with the functions of the C library, and problems as text for people.

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::ffi::{CStr, c_char, c_int, c_void};
use sha2::{Digest, Sha256};

pub type Result<T> = core::result::Result<T, String>;

const O_RDONLY: c_int = 0;
const O_RDWR: c_int = 2;
const O_CREAT: c_int = 0o100;
const O_EXCL: c_int = 0o200;
const SEEK_SET: c_int = 0;
const SEEK_END: c_int = 2;

const EEXIST: c_int = 17;
const ENOENT: c_int = 2;

unsafe extern "C" {
    fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    fn close(file: c_int) -> c_int;
    fn read(file: c_int, to: *mut c_void, size: usize) -> isize;
    fn write(file: c_int, from: *const c_void, size: usize) -> isize;
    fn lseek(file: c_int, offset: i64, whence: c_int) -> i64;
    fn fsync(file: c_int) -> c_int;
    fn rename(from: *const c_char, to: *const c_char) -> c_int;
    fn unlink(path: *const c_char) -> c_int;
    fn rmdir(path: *const c_char) -> c_int;
    fn mkdir(path: *const c_char, mode: u32) -> c_int;
    fn opendir(path: *const c_char) -> *mut c_void;
    fn closedir(directory: *mut c_void) -> c_int;
    fn hatpak_next(directory: *mut c_void, is_directory: *mut c_int) -> *const c_char;
    fn hatpak_is_recent(path: *const c_char) -> c_int;
    fn getentropy(to: *mut c_void, size: usize) -> c_int;
    fn strerror(number: c_int) -> *const c_char;
    fn __errno_location() -> *mut c_int;
}

/// A path as a C string. Those here never have a zero inside.
pub fn c(path: &str) -> Vec<u8> {
    [path.as_bytes(), b"\0"].concat()
}

fn errno() -> c_int {
    // SAFETY: it always returns a valid pointer, and there is one thread.
    unsafe { *__errno_location() }
}

fn problem(path: &str) -> String {
    // SAFETY: it returns a C string that stays until the next call.
    let why = unsafe { CStr::from_ptr(strerror(errno())) };
    format!("{path}: {}", why.to_string_lossy())
}

fn check(result: c_int, path: &str) -> Result<()> {
    match result {
        0 => Ok(()),
        _ => Err(problem(path)),
    }
}

/// An open file. It closes when this goes away.
pub struct File {
    number: c_int,
    path: String,
}

impl File {
    fn with(path: &str, flags: c_int) -> Result<Self> {
        // SAFETY: it's a C string.
        let number = unsafe { open(c(path).as_ptr().cast(), flags, 0o644) };
        match number {
            0.. => Ok(Self {
                number,
                path: path.into(),
            }),
            _ => Err(problem(path)),
        }
    }

    pub fn open(path: &str) -> Result<Self> {
        Self::with(path, O_RDONLY)
    }

    /// Makes a file that isn't there yet.
    pub fn new(path: &str) -> Result<Self> {
        Self::with(path, O_RDWR | O_CREAT | O_EXCL)
    }

    pub fn number(&self) -> c_int {
        self.number
    }

    pub fn size(&self) -> Result<u64> {
        // SAFETY: this only takes numbers.
        let end = unsafe { lseek(self.number, 0, SEEK_END) };
        u64::try_from(end).map_err(|_| problem(&self.path))
    }

    pub fn go_to(&self, place: u64) -> Result<()> {
        // SAFETY: as above.
        let place = unsafe { lseek(self.number, place as i64, SEEK_SET) };
        check(if place < 0 { -1 } else { 0 }, &self.path)
    }

    /// Returns 0 at the end.
    pub fn read(&self, to: &mut [u8]) -> Result<usize> {
        // SAFETY: that's the size of the buffer.
        let count = unsafe { read(self.number, to.as_mut_ptr().cast(), to.len()) };
        usize::try_from(count).map_err(|_| problem(&self.path))
    }

    pub fn read_exact(&self, mut to: &mut [u8]) -> Result<()> {
        while !to.is_empty() {
            let count = self.read(to)?;
            if count == 0 {
                return Err(format!("{}: it's cut off", self.path));
            }
            to = &mut to[count..];
        }
        Ok(())
    }

    pub fn write(&self, mut bytes: &[u8]) -> Result<()> {
        while !bytes.is_empty() {
            // SAFETY: that's the size of the buffer.
            let count = unsafe { write(self.number, bytes.as_ptr().cast(), bytes.len()) };
            match count {
                1.. => bytes = &bytes[count as usize..],
                _ => return Err(problem(&self.path)),
            }
        }
        Ok(())
    }

    /// Waits until the disk has it.
    pub fn sync(&self) -> Result<()> {
        // SAFETY: this only takes a number.
        check(unsafe { fsync(self.number) }, &self.path)
    }

    /// The SHA-256 hash of so many bytes from here on.
    pub fn hash(&self, mut size: u64) -> Result<[u8; 32]> {
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 64 << 10];
        while size > 0 {
            let part = size.min(buffer.len() as u64) as usize;
            self.read_exact(&mut buffer[..part])?;
            hash.update(&buffer[..part]);
            size -= part as u64;
        }
        Ok(hash.finalize().into())
    }
}

impl Drop for File {
    fn drop(&mut self) {
        // SAFETY: nobody else closes it.
        unsafe { close(self.number) };
    }
}

pub fn hash(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The whole file, if it's a text with at most so many bytes. None if there is no such file.
pub fn read_text(path: &str, most: u64) -> Result<Option<String>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(_) if errno() == ENOENT => return Ok(None),
        Err(why) => return Err(why),
    };
    let size = file.size()?;
    if size > most {
        return Err(format!("{path}: it's too large"));
    }
    file.go_to(0)?;
    let mut bytes = vec![0; size as usize];
    file.read_exact(&mut bytes)?;
    let text = String::from_utf8(bytes);
    text.map(Some).map_err(|_| format!("{path}: it isn't text"))
}

pub fn exists(path: &str) -> bool {
    File::open(path).is_ok()
}

/// Puts a file in the place of an older one, so that there is always a complete one.
/// `unfinished` is another path on the same disk.
pub fn replace(path: &str, text: &[u8], unfinished: &str) -> Result<()> {
    let file = File::new(unfinished)?;
    let written = file.write(text).and_then(|()| file.sync());
    drop(file);
    written.and_then(|()| move_to(unfinished, path))
}

pub fn move_to(from: &str, to: &str) -> Result<()> {
    // SAFETY: both are C strings.
    let result = unsafe { rename(c(from).as_ptr().cast(), c(to).as_ptr().cast()) };
    check(result, to)
}

/// Makes a directory, which can be there already.
pub fn make_directory(path: &str) -> Result<()> {
    // SAFETY: it's a C string.
    match unsafe { mkdir(c(path).as_ptr().cast(), 0o755) } {
        0 => Ok(()),
        _ if errno() == EEXIST => Ok(()),
        _ => Err(problem(path)),
    }
}

/// Removes a file, which can be gone already.
pub fn remove(path: &str) -> Result<()> {
    // SAFETY: it's a C string.
    match unsafe { unlink(c(path).as_ptr().cast()) } {
        0 => Ok(()),
        _ if errno() == ENOENT => Ok(()),
        _ => Err(problem(path)),
    }
}

/// Whether it changed in the last hour.
pub fn is_recent(path: &str) -> bool {
    // SAFETY: it's a C string.
    unsafe { hatpak_is_recent(c(path).as_ptr().cast()) != 0 }
}

/// Removes a directory with everything in it.
pub fn remove_all(path: &str) -> Result<()> {
    for (name, is_directory) in list(path)? {
        let inside = format!("{path}/{name}");
        match is_directory {
            true => remove_all(&inside)?,
            false => remove(&inside)?,
        }
    }
    // SAFETY: it's a C string.
    check(unsafe { rmdir(c(path).as_ptr().cast()) }, path)
}

/// The names in a directory in order, and whether each is a directory.
pub fn list(path: &str) -> Result<Vec<(String, bool)>> {
    // SAFETY: it's a C string.
    let directory = unsafe { opendir(c(path).as_ptr().cast()) };
    if directory.is_null() {
        return Err(problem(path));
    }
    let mut all = Vec::new();
    loop {
        let mut is_directory = 0;
        // SAFETY: the directory is open, and that's a number.
        let name = unsafe { hatpak_next(directory, &mut is_directory) };
        if name.is_null() {
            break;
        }
        // SAFETY: it's a C string until the next call.
        let name = unsafe { CStr::from_ptr(name) };
        all.push((name.to_string_lossy().to_string(), is_directory != 0));
    }
    // SAFETY: nothing uses it any more.
    unsafe { closedir(directory) };
    all.sort();
    Ok(all)
}

/// A name that nobody else uses.
pub fn new_name() -> Result<String> {
    let mut bytes = [0; 16];
    // SAFETY: that's the size of the buffer.
    let result = unsafe { getentropy(bytes.as_mut_ptr().cast(), bytes.len()) };
    check(result, "random numbers")?;
    Ok(hatpak_core::to_hex(&bytes))
}
