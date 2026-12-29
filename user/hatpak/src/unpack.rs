//! Unpacks what is in a `.hatpak`, after its signature was checked.

use crate::files::{File, Result, make_directory};
use alloc::{format, string::String, vec, vec::Vec};
use core::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr::{null, null_mut},
};
use hatpak_core::clean_path;
use libarchive as _;

/// More than any program should need. The user's disk is the other limit.
const MAX_FILES: usize = 10_000;
const MAX_BYTES: u64 = 2 << 30;

const ARCHIVE_EOF: c_int = 1;
const ARCHIVE_OK: c_int = 0;
const FILE: u32 = 0o100_000;
const DIRECTORY: u32 = 0o040_000;

type Archive = *mut c_void;
type Entry = *mut c_void;
type Callback = unsafe extern "C" fn(Archive, *mut c_void) -> c_int;

unsafe extern "C" {
    fn archive_read_new() -> Archive;
    fn archive_read_support_filter_gzip(archive: Archive) -> c_int;
    fn archive_read_support_format_tar(archive: Archive) -> c_int;
    fn archive_read_open(
        archive: Archive,
        data: *mut c_void,
        open: Option<Callback>,
        read: unsafe extern "C" fn(Archive, *mut c_void, *mut *const c_void) -> isize,
        close: Option<Callback>,
    ) -> c_int;
    fn archive_read_next_header(archive: Archive, entry: *mut Entry) -> c_int;
    fn archive_entry_pathname(entry: Entry) -> *const c_char;
    fn archive_entry_hardlink(entry: Entry) -> *const c_char;
    fn archive_entry_filetype(entry: Entry) -> u32;
    fn archive_read_data(archive: Archive, to: *mut c_void, size: usize) -> isize;
    fn archive_error_string(archive: Archive) -> *const c_char;
    fn archive_read_free(archive: Archive) -> c_int;
}

struct Source<'a> {
    file: &'a File,
    left: u64,
    buffer: Vec<u8>,
}

/// Gives libarchive the next part, and nothing at the end.
unsafe extern "C" fn next(_: Archive, source: *mut c_void, part: *mut *const c_void) -> isize {
    // SAFETY: that's what `unpack` handed over, and nobody else uses it now.
    let source = unsafe { &mut *source.cast::<Source>() };
    let size = source.left.min(source.buffer.len() as u64) as usize;
    // SAFETY: libarchive has room for that. The buffer stays until it's done.
    unsafe { part.write(source.buffer.as_ptr().cast()) };
    match source.file.read(&mut source.buffer[..size]) {
        Ok(count) => {
            source.left -= count as u64;
            count as isize
        }
        Err(_) => -1,
    }
}

/// Unpacks so many bytes of the file, from where it is, into an empty directory. Whoever calls
/// this has to [`sync`](File::sync) a file after it. The disk keeps the order of changes, so
/// that covers these too.
pub fn unpack(file: &File, size: u64, directory: &str) -> Result<()> {
    let mut source = Source {
        file,
        left: size,
        buffer: vec![0; 64 << 10],
    };
    // SAFETY: each archive is freed once, and `source` stays longer than that.
    unsafe {
        let archive = archive_read_new();
        if archive.is_null() {
            return Err("out of memory".into());
        }
        archive_read_support_filter_gzip(archive);
        archive_read_support_format_tar(archive);
        let opened = archive_read_open(archive, (&raw mut source).cast(), None, next, None);
        let result = match opened {
            ARCHIVE_OK => take_all(archive, directory),
            _ => Err(problem(archive)),
        };
        archive_read_free(archive);
        result.map_err(|why| format!("can't unpack it: {why}"))
    }
}

/// # Safety
/// The archive must be open.
unsafe fn problem(archive: Archive) -> String {
    // SAFETY: passed on to the caller. It's null or a C string.
    let why = unsafe {
        let why = archive_error_string(archive);
        (!why.is_null()).then(|| CStr::from_ptr(why))
    };
    why.map_or("it's damaged".into(), |why| why.to_string_lossy().into())
}

/// # Safety
/// As for [`problem`].
unsafe fn take_all(archive: Archive, directory: &str) -> Result<()> {
    let mut buffer = vec![0; 64 << 10];
    let (mut files, mut bytes) = (0, 0);
    loop {
        let mut entry = null_mut();
        // SAFETY: the archive is open. An entry stays until the next one.
        let (path, is_link, kind) = unsafe {
            match archive_read_next_header(archive, &mut entry) {
                ARCHIVE_OK => {}
                ARCHIVE_EOF => return Ok(()),
                _ => return Err(problem(archive)),
            }
            let path = archive_entry_pathname(entry);
            if path.is_null() {
                return Err("a file has no name".into());
            }
            let is_link = archive_entry_hardlink(entry) != null();
            (CStr::from_ptr(path), is_link, archive_entry_filetype(entry))
        };
        let shown = path.to_string_lossy();
        let path = path.to_str().ok().and_then(clean_path);
        let path = path.ok_or_else(|| format!("{shown:?} is no path for a file"))?;
        files += 1;
        if files > MAX_FILES {
            return Err("it has too many files".into());
        }
        if path.is_empty() {
            continue;
        }
        // Not everyone lists directories before the files in them.
        for (end, _) in path.match_indices('/') {
            make_directory(&format!("{directory}/{}", &path[..end]))?;
        }
        let path = format!("{directory}/{path}");
        match kind {
            DIRECTORY => make_directory(&path)?,
            FILE if !is_link => {
                // Fails if the archive has it twice.
                let file = File::new(&path)?;
                loop {
                    let to = buffer.as_mut_ptr().cast();
                    // SAFETY: that's the size of the buffer.
                    let count = unsafe { archive_read_data(archive, to, buffer.len()) };
                    let Ok(count) = usize::try_from(count) else {
                        // SAFETY: as above.
                        return Err(unsafe { problem(archive) });
                    };
                    if count == 0 {
                        break;
                    }
                    bytes += count as u64;
                    if bytes > MAX_BYTES {
                        return Err("it's too large".into());
                    }
                    file.write(&buffer[..count])?;
                }
            }
            _ => return Err(format!("{shown:?} is neither a file nor a directory")),
        }
    }
}
