//! The files that C code finds. A program only has those that it was handed and
//! passed to [`add`] or [`mount`], and those it writes itself.
//!
//! What it writes outside of any [`mount`] is only in its own memory, and gone when
//! it ends, unless the program called [`keep_none`]. There are no directories of their own there. If a file is called
//! `etc/fonts/a.conf`, then `etc` and `etc/fonts` are directories.
//!
//! A program starts in the directory that `PWD` in its environment names. A capability
//! named `.` is for that one. Without either, it starts at the top, where `/etc` and
//! `etc` are the same.

use crate::{
    Local,
    heap::{free, realloc},
    picker, proc, service, wants,
};
use alloc::vec::Vec;
use core::ptr::{self, null_mut};
use rt::{Endpoint, files::Open};

const MAX_FILES: usize = 128;
const MAX_NAME: usize = 256;

#[derive(Clone, Copy)]
pub(crate) struct Name {
    bytes: [u8; MAX_NAME],
    length: usize,
}

/// The current directory.
static CURRENT: Local<Name> = Local::new(Name::TOP);

impl Name {
    pub(crate) const TOP: Self = Self {
        bytes: [0; MAX_NAME],
        length: 0,
    };

    pub(crate) fn current() -> Self {
        CURRENT.with(|name| *name)
    }

    pub(crate) fn make_current(self) {
        CURRENT.with(|name| *name = self);
    }

    /// Where a path leads from the current directory.
    pub(crate) fn new(path: &[u8]) -> Result<Self, Failure> {
        Self::current().join(path)
    }

    /// Where a path leads from here. Leaves out what makes no difference: slashes at
    /// both ends, double slashes, `.`, and `..` with what it goes back from. There are
    /// no links, so that's always right.
    pub(crate) fn join(self, path: &[u8]) -> Result<Self, Failure> {
        let mut name = match path.first() {
            None => return Err(Failure::NotFound),
            Some(b'/') => Self::TOP,
            Some(_) => self,
        };
        for part in path.split(|b| *b == b'/') {
            match part {
                b"" | b"." => {}
                b".." => {
                    name = name.parent();
                }
                part => {
                    if name.length > 0 {
                        name.push(b"/")?;
                    }
                    name.push(part)?;
                }
            }
        }
        Ok(name)
    }

    fn push(&mut self, more: &[u8]) -> Result<(), Failure> {
        let place = self.bytes.get_mut(self.length..self.length + more.len());
        place.ok_or(Failure::NameTooLong)?.copy_from_slice(more);
        self.length += more.len();
        Ok(())
    }

    pub(crate) fn get(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    /// An empty one is what it starts from itself.
    fn from_part(part: &[u8]) -> Result<Self, Failure> {
        let mut name = Self::TOP;
        name.push(part).map(|()| name)
    }

    /// The directory that this is in. That of the top is the top.
    pub(crate) fn parent(mut self) -> Self {
        let last = self.get().iter().rposition(|b| *b == b'/');
        self.length = last.unwrap_or(0);
        self
    }

    /// If this is inside of a directory, the rest of its path from there.
    pub(crate) fn inside(&self, directory: &Self) -> Option<&[u8]> {
        if directory.length == 0 {
            return Some(self.get());
        }
        self.get().strip_prefix(directory.get())?.strip_prefix(b"/")
    }
}

/// Something with a name.
#[derive(Clone, Copy)]
enum Entry {
    File(File),
    /// Everything from here on is in the file service.
    Mount(Name, Open),
}

impl Entry {
    fn name(&self) -> &Name {
        match self {
            Self::File(file) => &file.name,
            Self::Mount(name, _) => name,
        }
    }

    fn is_gone(&self) -> bool {
        matches!(self, Self::File(file) if file.is_gone)
    }
}

#[derive(Clone, Copy)]
struct File {
    name: Name,
    data: *mut u8,
    length: usize,
    /// How much memory there is. None if the file can't change, because its memory
    /// isn't from the heap.
    room: Option<usize>,
    /// How often it's open.
    users: usize,
    /// Whether it was removed while it was open. Nobody finds it any more, and it goes when the
    /// last one closes it.
    is_gone: bool,
}

static FILES: Local<[Option<Entry>; MAX_FILES]> = Local::new([None; MAX_FILES]);

/// Why something failed, as C sees it.
#[derive(Clone, Copy, Debug)]
#[repr(i32)]
pub enum Failure {
    NotPermitted = 1,
    NotFound = 2,
    /// That program has ended.
    NoProcess = 3,
    /// The program handled a signal in the meantime.
    Interrupted = 4,
    /// The file service is gone.
    Broken = 5,
    NotOpen = 9,
    TryAgain = 11,
    NoMemory = 12,
    NotAllowed = 13,
    Busy = 16,
    Exists = 17,
    /// Files can't move between the program's memory and the file service.
    Elsewhere = 18,
    NotDirectory = 20,
    IsDirectory = 21,
    BadArgument = 22,
    TooManyOpen = 24,
    NotTerminal = 25,
    NoSpace = 28,
    NotSeekable = 29,
    /// Nobody is at the other end.
    Disconnected = 32,
    /// There is no room for the result.
    TooSmall = 34,
    NameTooLong = 36,
    NotEmpty = 39,
    NotSocket = 88,
    NotSupported = 95,
    WrongFamily = 97,
    Offline = 100,
    /// The network has no way there.
    NoWay = 101,
    /// The other side hung up in the middle.
    Reset = 104,
    Connected = 106,
    NotConnected = 107,
    TimedOut = 110,
    Refused = 111,
    /// It started to connect before.
    Already = 114,
    /// It started to connect now.
    InProgress = 115,
    /// The user doesn't want to.
    Cancelled = 125,
}

/// What a path leads to. It never stays around for long, so its size is fine.
#[derive(Clone, Copy)]
#[expect(clippy::large_enum_variant)]
pub(crate) enum Kind {
    File(usize),
    Directory,
    /// It may not exist. The path goes from something open in the file service.
    Served(Open, Name),
}

fn new(entry: Entry) -> Result<usize, Failure> {
    FILES.with(|files| {
        let i = files.iter().position(Option::is_none);
        let i = i.ok_or(Failure::NoSpace)?;
        files[i] = Some(entry);
        Ok(i)
    })
}

/// Lets C code read this as a file.
pub fn add(name: &str, data: &'static [u8]) -> Result<(), Failure> {
    let name = Name::new(name.as_bytes())?;
    let file = File {
        name,
        data: data.as_ptr().cast_mut(),
        length: data.len(),
        room: None,
        users: 0,
        is_gone: false,
    };
    new(Entry::File(file)).map(|_| ())
}

/// Lets C code use a directory or file of the file service under this path. It can
/// do what the grant allows. If one is inside of another, the inner one counts.
///
/// The grant itself isn't needed after that.
pub fn mount(path: &str, grant: Endpoint) -> Result<(), Failure> {
    mount_at(Name::new(path.as_bytes())?, grant)
}

/// The same, but in place of what was mounted under exactly this path before.
pub(crate) fn mount_again(path: &str, grant: Endpoint) -> Result<(), Failure> {
    let name = Name::new(path.as_bytes())?;
    let open = service::open_grant(grant)?;
    let old = FILES.with(|files| {
        files.iter_mut().flatten().find_map(|entry| match entry {
            Entry::Mount(place, old) if place.get() == name.get() => {
                Some(core::mem::replace(old, open))
            }
            _ => None,
        })
    });
    if let Some(old) = old {
        service::close(old);
        return Ok(());
    }
    let result = new(Entry::Mount(name, open));
    if result.is_err() {
        service::close(open);
    }
    result.map(|_| ())
}

/// Takes back what [`mount_again`] did.
pub(crate) fn unmount(path: &str) {
    let Ok(name) = Name::new(path.as_bytes()) else {
        return;
    };
    let old = FILES.with(|files| {
        let is_it =
            |entry: &Entry| matches!(entry, Entry::Mount(place, _) if place.get() == name.get());
        let slot = files
            .iter_mut()
            .find(|slot| slot.as_ref().is_some_and(is_it));
        slot.and_then(Option::take)
    });
    if let Some(Entry::Mount(_, old)) = old {
        service::close(old);
    }
}

pub(crate) fn mount_at(name: Name, grant: Endpoint) -> Result<(), Failure> {
    let open = service::open_grant(grant)?;
    let result = new(Entry::Mount(name, open));
    if result.is_err() {
        service::close(open);
    }
    result.map(|_| ())
}

/// Mounts every directory and file that this program was started with, where it really is,
/// and starts where `PWD` says. It may not have that directory itself.
pub(crate) fn mount_given() -> Result<(), Failure> {
    let current = rt::start::variable("PWD").filter(|path| path.starts_with('/'));
    for (name, handle) in rt::start::page().capabilities() {
        if name.starts_with('/') {
            mount(name, Endpoint(handle))?;
        } else if let Some(name) = name.strip_prefix("./") {
            let top = Name::new(current.unwrap_or("/").as_bytes())?;
            mount_at(top.join(name.as_bytes())?, Endpoint(handle))?;
        } else if name == "." {
            // If nobody says where it is, it's the top.
            let path = current.unwrap_or("/");
            mount(path, Endpoint(handle))?;
        }
    }
    if let Some(path) = current {
        Name::new(path.as_bytes())?.make_current();
    }
    Ok(())
}

/// Everything that is mounted inside of a directory.
pub(crate) fn mounts_in(directory: &Name) -> Vec<Name> {
    FILES.with(|files| {
        let mounts = files.iter().flatten().filter_map(|entry| match entry {
            Entry::Mount(place, _) => place.inside(directory).map(|_| *place),
            Entry::File(_) => None,
        });
        mounts.collect()
    })
}

/// What is at a path. If the program doesn't have that but can ask the user for it, this
/// does, and waits for the answer. So the caller must not have references to anything that
/// other threads change.
pub(crate) fn find(name: &Name) -> Result<Option<Kind>, Failure> {
    if let Some(rest) = name.get().strip_prefix(b"picked/") {
        picker::take(rest);
    }
    if proc::is_directory(name) {
        return Ok(Some(Kind::Directory));
    }
    match look_up(name)? {
        Some(Kind::Served(open, rest)) => Ok(Some(Kind::Served(open, rest))),
        // What the program has in its own memory must not hide it.
        _ if wants::file(name)? => look_up(name),
        found => Ok(found),
    }
}

/// The same without asking anyone. So it only finds what the program has.
pub(crate) fn find_own(name: &Name) -> Result<Option<Kind>, Failure> {
    look_up(name)
}

fn look_up(name: &Name) -> Result<Option<Kind>, Failure> {
    let found = FILES.with(|files| {
        // The innermost mount.
        let mounts = files.iter().flatten().filter_map(|entry| match entry {
            Entry::Mount(place, open) if place.get() == name.get() => {
                Some((place.length, *open, &[][..]))
            }
            Entry::Mount(place, open) => Some((place.length, *open, name.inside(place)?)),
            Entry::File(_) => None,
        });
        if let Some((_, open, rest)) = mounts.max_by_key(|(length, ..)| *length) {
            return Some(Name::from_part(rest).map(|rest| Kind::Served(open, rest)));
        }
        let mut all = files.iter().enumerate();
        all.find_map(|(i, entry)| {
            let entry = entry.as_ref().filter(|entry| !entry.is_gone())?;
            if entry.name().get() == name.get() {
                return Some(Ok(Kind::File(i)));
            }
            entry.name().inside(name).map(|_| Ok(Kind::Directory))
        })
    });
    let found = found.transpose()?;
    // The top is there even without files.
    Ok(found.or((name.length == 0).then_some(Kind::Directory)))
}

/// Calls `f` with the next name in a directory in memory, and whether that's a directory
/// itself. Returns whether there was one. `next` starts at 0.
pub(crate) fn list(directory: &Name, next: &mut usize, f: impl FnOnce(&[u8], bool)) -> bool {
    if proc::is_directory(directory) {
        return proc::list(directory, next, f).unwrap_or(false);
    }
    FILES.with(|files| {
        // The first part of a file's path from there.
        let child = |entry: &Option<Entry>| {
            let entry = entry.as_ref().filter(|entry| !entry.is_gone())?;
            let rest = entry.name().inside(directory)?;
            let end = rest.iter().position(|b| *b == b'/');
            let name = Name::from_part(&rest[..end.unwrap_or(rest.len())]).ok()?;
            // Few programs mount a single file, and `stat` knows better.
            let is_directory = end.is_some() || matches!(entry, Entry::Mount(..));
            Some((name, is_directory))
        };
        while let Some(file) = files.get(*next) {
            let before = &files[..*next];
            *next += 1;
            let Some((name, is_directory)) = child(file) else {
                continue;
            };
            // Another file in the same directory was first.
            let is_same = |(other, _): (Name, bool)| other.get() == name.get();
            if before.iter().filter_map(child).any(is_same) {
                continue;
            }
            f(name.get(), is_directory);
            return true;
        }
        false
    })
}

fn with<R>(i: usize, f: impl FnOnce(&mut File) -> R) -> Result<R, Failure> {
    FILES.with(|files| match &mut files[i] {
        Some(Entry::File(file)) => Ok(f(file)),
        _ => Err(Failure::NotFound),
    })
}

static KEEPS_NONE: Local<bool> = Local::new(false);

/// From now on, C code can't make files that are only in memory. That's for programs
/// where people would lose what they wanted to save. Their own temporary files are fine.
pub fn keep_none() {
    KEEPS_NONE.with(|none| *none = true);
}

/// Whether C code can make files in a directory that are only in memory.
pub(crate) fn keeps_new(directory: &Name) -> bool {
    KEEPS_NONE.with(|none| !*none) && !is_real(directory)
}

/// Whether a directory is one of the system, of which this program only has parts. A file that
/// is only in memory would look saved there. The top doesn't count, because programs without
/// any files start there.
pub(crate) fn is_real(directory: &Name) -> bool {
    let first = directory.get().split(|b| *b == b'/').next();
    directory.length > 0
        && (matches!(first, Some(b"etc" | b"usr")) || !mounts_in(directory).is_empty())
}

/// Makes an empty file. There must not be one. `is_own` says that the program insists on a new
/// one, so nobody typed the name.
pub(crate) fn create(name: Name, is_own: bool) -> Result<usize, Failure> {
    // Nobody looks for what they saved among the temporary files of a program.
    let is_temporary = is_own && name.get().starts_with(b"tmp/") && !is_real(&name.parent());
    // Beside something that the user picked, it would look saved.
    let is_picked = [&b"picked/"[..], b"folders/"]
        .iter()
        .any(|place| name.get().starts_with(place));
    if !is_temporary && (!keeps_new(&name.parent()) || is_picked) {
        return Err(Failure::NotAllowed);
    }
    new(Entry::File(File {
        name,
        data: null_mut(),
        length: 0,
        room: Some(0),
        users: 0,
        is_gone: false,
    }))
}

/// Checks that a file can be written to. Empties it if asked.
pub(crate) fn prepare_to_write(i: usize, empty: bool) -> Result<(), Failure> {
    with(i, |file| {
        file.room.ok_or(Failure::NotAllowed)?;
        if empty {
            file.length = 0;
        }
        Ok(())
    })?
}

/// Keeps track of how often a file is open.
pub(crate) fn count_open(i: usize, change: isize) {
    let is_unused = with(i, |file| {
        file.users = file.users.saturating_add_signed(change);
        file.is_gone && file.users == 0
    });
    if matches!(is_unused, Ok(true)) {
        let _ = remove(i);
    }
}

pub(crate) fn can_change(i: usize) -> bool {
    with(i, |file| file.room.is_some()).unwrap_or(false)
}

pub(crate) fn length(i: usize) -> usize {
    with(i, |file| file.length).unwrap_or(0)
}

/// Copies bytes from a place in the file, and returns how many there were.
///
/// # Safety
/// `to` must have room for `length` bytes, outside of the file.
pub(crate) unsafe fn read(i: usize, from: usize, to: *mut u8, length: usize) -> usize {
    with(i, |file| {
        let length = length.min(file.length.saturating_sub(from));
        if length > 0 {
            // SAFETY: the file has that many from there on, and the caller
            // guarantees the rest.
            unsafe { ptr::copy_nonoverlapping(file.data.add(from), to, length) };
        }
        length
    })
    .unwrap_or(0)
}

/// Writes all bytes at a place in the file. It grows as needed, with zeros in any
/// gap.
pub(crate) fn write(i: usize, at: usize, bytes: &[u8]) -> Result<(), Failure> {
    let end = at.checked_add(bytes.len()).ok_or(Failure::NoMemory)?;
    with(i, |file| {
        let room = file.room.ok_or(Failure::NotAllowed)?;
        if end > room {
            let more = end.max(room * 2).max(256);
            // SAFETY: the data is null or from the heap.
            let data = unsafe { realloc(file.data, more) };
            if data.is_null() {
                return Err(Failure::NoMemory);
            }
            (file.data, file.room) = (data, Some(more));
        }
        // SAFETY: there is room up to `end` now, and nobody can have a slice of
        // the file's own memory.
        unsafe {
            if at > file.length {
                file.data.add(file.length).write_bytes(0, at - file.length);
            }
            if !bytes.is_empty() {
                ptr::copy_nonoverlapping(bytes.as_ptr(), file.data.add(at), bytes.len());
            }
        }
        file.length = file.length.max(end);
        Ok(())
    })?
}

/// Cuts the file off, or adds zeros.
pub(crate) fn resize(i: usize, size: usize) -> Result<(), Failure> {
    let length = length(i);
    if size > length {
        // Fills the gap.
        write(i, size, &[])?;
    }
    with(i, |file| {
        file.room.ok_or(Failure::NotAllowed)?;
        file.length = size;
        Ok(())
    })?
}

/// Whoever still has the file open can go on with it.
pub(crate) fn remove(i: usize) -> Result<(), Failure> {
    let (data, room, users) = with(i, |file| (file.data, file.room, file.users))?;
    room.ok_or(Failure::NotAllowed)?;
    if users > 0 {
        return with(i, |file| file.is_gone = true);
    }
    // SAFETY: it's null or from the heap, and only the file used it.
    unsafe { free(data) };
    FILES.with(|files| files[i] = None);
    Ok(())
}

pub(crate) fn rename(i: usize, name: Name) -> Result<(), Failure> {
    with(i, |file| {
        file.room.ok_or(Failure::NotAllowed)?;
        file.name = name;
        Ok(())
    })?
}
