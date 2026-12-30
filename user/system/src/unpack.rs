//! Unpacks the layers of an image while they come in. Large files go straight to the store,
//! so an image can be larger than the memory.

use crate::{
    service::Service,
    web::{LayerDownload, Result},
};
use alloc::{format, rc::Rc, string::String, vec, vec::Vec};
use core::{
    ffi::{CStr, c_char, c_int, c_void},
    ptr::null_mut,
};
use libarchive as _;
use store::File;
use system_core::protocol::SHARED;
use system_image::{
    distro::{Contents, is_read},
    layers::{Node, Stack, clean},
};

/// Larger ones go to the store before their hash is known, also if it has them already.
const MAX_WHOLE: u64 = 16 << 20;
/// Files that say something about the image. They stay in memory.
const MAX_READ: u64 = 4 << 20;
const MAX_FILES: usize = 100_000;

const ARCHIVE_EOF: c_int = 1;
const ARCHIVE_OK: c_int = 0;
const FILE: u32 = 0o100_000;
const DIRECTORY: u32 = 0o040_000;
const LINK: u32 = 0o120_000;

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
    fn archive_entry_symlink(entry: Entry) -> *const c_char;
    fn archive_entry_filetype(entry: Entry) -> u32;
    fn archive_entry_size(entry: Entry) -> i64;
    fn archive_read_data(archive: Archive, to: *mut c_void, size: usize) -> isize;
    fn archive_error_string(archive: Archive) -> *const c_char;
    fn archive_read_free(archive: Archive) -> c_int;
}

/// A file that is in the store.
#[derive(Clone)]
pub struct Item {
    pub file: File,
    /// See [`is_read`].
    bytes: Option<Rc<[u8]>>,
}

impl Contents for Item {
    fn bytes(&self) -> Option<&[u8]> {
        self.bytes.as_deref()
    }
}

struct Source<'a> {
    download: &'a mut LayerDownload,
    part: Vec<u8>,
    problem: Option<String>,
    progress: &'a mut dyn FnMut(usize),
}

impl Source<'_> {
    fn next(&mut self) -> Result<()> {
        self.download.next(&mut self.part)?;
        (self.progress)(self.part.len());
        Ok(())
    }
}

/// Gives libarchive the next part, and nothing at the end.
unsafe extern "C" fn next(_: Archive, source: *mut c_void, part: *mut *const c_void) -> isize {
    // SAFETY: that's what `unpack` handed over, and nobody else uses it now.
    let source = unsafe { &mut *source.cast::<Source>() };
    match source.next() {
        Ok(()) => {
            // SAFETY: libarchive has room for that. The part stays until the next call.
            unsafe { part.write(source.part.as_ptr().cast()) };
            source.part.len() as isize
        }
        Err(why) => {
            source.problem = Some(why);
            -1
        }
    }
}

/// Puts all files of a layer into the store, and on top of the other layers. Calls `progress`
/// with the size of each part that came.
pub fn unpack(
    download: &mut LayerDownload,
    service: &Service,
    stack: &mut Stack<Item>,
    progress: &mut dyn FnMut(usize),
) -> Result<()> {
    let mut source = Source {
        download,
        part: Vec::new(),
        problem: None,
        progress,
    };
    let data = &raw mut source;
    // SAFETY: the archive is freed once, and `source` stays longer than that. Only libarchive
    // uses it until then.
    let result = unsafe {
        let archive = archive_read_new();
        if archive.is_null() {
            return Err("out of memory".into());
        }
        archive_read_support_filter_gzip(archive);
        archive_read_support_format_tar(archive);
        let result = match archive_read_open(archive, data.cast(), None, next, None) {
            ARCHIVE_OK => take_all(archive, service, stack),
            _ => Err(problem(archive)),
        };
        archive_read_free(archive);
        result
    };
    // That's the real one, if there is any.
    if let Some(why) = source.problem {
        return Err(why);
    }
    result?;
    // Some layers have more after the end of the archive. The digest is for all of it.
    loop {
        source.next()?;
        if source.part.is_empty() {
            return Ok(());
        }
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
    let why = why.map_or("it's damaged".into(), CStr::to_string_lossy);
    format!("can't unpack the image: {why}")
}

/// # Safety
/// As for [`problem`].
unsafe fn take_all(archive: Archive, service: &Service, stack: &mut Stack<Item>) -> Result<()> {
    for _ in 0..MAX_FILES {
        let mut entry = null_mut();
        // SAFETY: the archive is open.
        match unsafe { archive_read_next_header(archive, &mut entry) } {
            ARCHIVE_OK => {}
            ARCHIVE_EOF => return Ok(()),
            // SAFETY: as above.
            _ => return Err(unsafe { problem(archive) }),
        }
        // SAFETY: an entry stays until the next one. Its texts are null or C strings.
        let (path, name, link, kind, size) = unsafe {
            let text = |text: *const c_char| (!text.is_null()).then(|| CStr::from_ptr(text));
            (
                text(archive_entry_pathname(entry)),
                text(archive_entry_hardlink(entry)),
                text(archive_entry_symlink(entry)),
                archive_entry_filetype(entry),
                archive_entry_size(entry),
            )
        };
        let path = clean(path.ok_or("a file in the image has no name")?.to_bytes())?;
        if stack.remove(&path) {
            continue;
        }
        if let Some(name) = name {
            stack.add_name(&path, &clean(name.to_bytes())?)?;
            continue;
        }
        let node = match (kind, link) {
            (DIRECTORY, _) => Node::Directory,
            (LINK, Some(to)) => Node::Link(to.to_string_lossy().into_owned()),
            (FILE, _) => {
                let size = u64::try_from(size).map_err(|_| "a file in the image has no size")?;
                // SAFETY: as above.
                let item = unsafe { take(archive, service, &path, size) };
                Node::File(item.map_err(|why| format!("/{path}: {why}"))?)
            }
            _ => return Err(format!("/{path} is neither a file nor a directory")),
        };
        stack.add(&path, node)?;
    }
    Err("the image has too many files".into())
}

/// # Safety
/// As for [`problem`].
unsafe fn take(archive: Archive, service: &Service, path: &str, size: u64) -> Result<Item> {
    // Reads as much as there is, up to that size.
    let read = |size: usize| {
        let mut part = vec![0; size];
        let mut done = 0;
        while done < size {
            let to = &mut part[done..];
            // SAFETY: passed on to the caller, and that's the size of the buffer.
            let count = unsafe { archive_read_data(archive, to.as_mut_ptr().cast(), to.len()) };
            match usize::try_from(count) {
                Ok(0) => break,
                Ok(count) => done += count,
                // SAFETY: passed on to the caller.
                Err(_) => return Err(unsafe { problem(archive) }),
            }
        }
        part.truncate(done);
        Ok(part)
    };
    let is_read = is_read(path);
    if is_read && size > MAX_READ {
        return Err("it's too large".into());
    }
    if size > MAX_WHOLE {
        let mut left = size;
        let file = service.add_parts(size, || {
            let part = read(left.min(SHARED as u64) as usize)?;
            left -= part.len() as u64;
            Ok(part)
        })?;
        return Ok(Item { file, bytes: None });
    }
    let contents = read(size as usize)?;
    if contents.len() as u64 != size {
        return Err("it isn't complete".into());
    }
    Ok(Item {
        file: service.add(&contents)?,
        bytes: is_read.then(|| contents.into()),
    })
}

impl Item {
    /// Something that isn't in the image itself.
    pub fn new(service: &Service, contents: &[u8]) -> Result<Self> {
        Ok(Self {
            file: service.add(contents)?,
            bytes: None,
        })
    }
}
