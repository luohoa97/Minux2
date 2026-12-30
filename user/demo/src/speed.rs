//! Measures how fast files are, for `cargo xtask speed`.

use crate::{LOG, MEMORY, SPACE};
use core::fmt;
use rt::{
    Endpoint, clock,
    files::{Files, MAX_NAME, Open, entry, flags},
    service::EXTRAS,
};

/// The directories that init's service list grants.
const SYSTEM: Endpoint = Endpoint(EXTRAS + 3);
const TEMPORARY: Endpoint = Endpoint(EXTRAS + 4);

/// Where the buffer goes. Nothing else here uses addresses like this.
const BUFFER: u64 = 0x10_0000_0000;

/// How much a program reads or writes at once.
const STEP: usize = 64 << 10;
/// The size of the large file that this writes.
const LARGE: usize = 32 << 20;
/// How many small files it reads and writes, and what counts as small.
const FILES: usize = 300;
const SMALL: u64 = 16 << 10;
const WRITTEN: usize = 4000;

/// How long a path can be here. Longer ones don't count.
const PATH: usize = 120;

#[derive(Clone, Copy)]
struct Path {
    text: [u8; PATH],
    length: usize,
}

impl Path {
    const EMPTY: Self = Self {
        text: [0; PATH],
        length: 0,
    };

    fn new(text: &[u8]) -> Self {
        let mut path = Self::EMPTY;
        path.text[..text.len()].copy_from_slice(text);
        path.length = text.len();
        path
    }

    fn join(&self, name: &[u8]) -> Option<Self> {
        let mut path = *self;
        let end = self.length + 1 + name.len();
        path.text.get_mut(self.length..end)?[0] = b'/';
        path.text[self.length + 1..end].copy_from_slice(name);
        path.length = end;
        Some(path)
    }

    fn get(&self) -> &[u8] {
        &self.text[..self.length]
    }
}

struct List {
    paths: [Path; FILES],
    count: usize,
}

/// What this needs that is too large for the stack.
struct Room {
    data: [u8; STEP],
    small: List,
    directories: List,
}

/// How long something took, for so many bytes and files.
struct Took {
    what: &'static str,
    time: u64,
    bytes: u64,
    files: usize,
}

impl fmt::Display for Took {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Self {
            what,
            time,
            bytes,
            files,
        } = *self;
        write!(f, "speed: {what}: ")?;
        match files {
            1 => write!(f, "{} MB", bytes >> 20)?,
            _ => write!(f, "{files} files")?,
        }
        write!(f, " in {time} ms")?;
        let time = time.max(1);
        match files {
            1 => write!(f, ", {} MB/s", bytes * 1000 / time >> 20),
            _ => write!(f, ", {} files/s", files as u64 * 1000 / time),
        }
    }
}

pub fn measure() -> Option<()> {
    static mut ROOM: Room = Room {
        data: [0; STEP],
        small: List {
            paths: [Path::EMPTY; FILES],
            count: 0,
        },
        directories: List {
            paths: [Path::EMPTY; FILES],
            count: 0,
        },
    };
    let room = &raw mut ROOM;
    // SAFETY: this runs once, and nothing else uses it.
    let room = unsafe { &mut *room };
    // SAFETY: nothing else uses these addresses.
    let (mut files, system) = unsafe { Files::connect(SYSTEM, SPACE, MEMORY, BUFFER) }.ok()?;
    let temporary = files.adopt(TEMPORARY).ok()?;

    let largest = find_largest(&mut files, system, &mut room.data)?;
    find_small(&mut files, system, room)?;
    let Room { data, small, .. } = room;
    let small = &small.paths[..small.count];
    for what in ["large file of /usr", "the same again"] {
        let start = clock();
        let bytes = read(&mut files, system, largest.get(), data)?;
        say(what, start, bytes, 1)?;
    }
    for what in ["small files of /usr", "the same again"] {
        let start = clock();
        let mut bytes = 0;
        for path in small {
            bytes += read(&mut files, system, path.get(), data)?;
        }
        say(what, start, bytes, small.len())?;
    }

    data.fill(7);
    let new = flags::READ | flags::WRITE | flags::CREATE | flags::EXCLUSIVE;
    let start = clock();
    let file = files.open(temporary, b"large", new).ok()?;
    for i in 0..LARGE / STEP {
        let (count, _) = files.write(file, (i * STEP) as u64, data).ok()?;
        (count == STEP).then_some(())?;
    }
    files.save(file).ok()?;
    say("write and save a large file", start, LARGE as u64, 1)?;
    files.close(file).ok()?;

    let name = |i: usize| [b's', digit(i / 100), digit(i / 10 % 10), digit(i % 10)];
    let start = clock();
    for i in 0..FILES {
        let file = files.open(temporary, &name(i), new).ok()?;
        files.write(file, 0, &data[..WRITTEN]).ok()?;
        files.close(file).ok()?;
    }
    let file = files.open(temporary, &name(0), flags::READ).ok()?;
    files.save(file).ok()?;
    files.close(file).ok()?;
    say("write small files and save once", start, 0, FILES)?;

    let start = clock();
    let bytes = read(&mut files, temporary, b"large", data)?;
    say("read the large file", start, bytes, 1)?;
    let start = clock();
    for i in 0..FILES {
        read(&mut files, temporary, &name(i), data)?;
    }
    say("read the small files", start, 0, FILES)?;

    let start = clock();
    for i in 0..FILES / 10 {
        let file = files.open(temporary, &name(i), flags::WRITE).ok()?;
        files.write(file, 0, &data[..WRITTEN]).ok()?;
        files.save(file).ok()?;
        files.close(file).ok()?;
    }
    say("save after each small file", start, 0, FILES / 10)
}

fn digit(number: usize) -> u8 {
    b'0' + number as u8
}

fn say(what: &'static str, start: u64, bytes: u64, files: usize) -> Option<()> {
    let time = clock() - start;
    let took = Took {
        what,
        time,
        bytes,
        files,
    };
    LOG.line(format_args!("{took}")).ok()
}

/// Reads a whole file, and returns its size.
fn read(files: &mut Files, at: Open, path: &[u8], data: &mut [u8]) -> Option<u64> {
    let file = files.open(at, path, flags::READ).ok()?;
    let mut done = 0;
    loop {
        let count = files.read(file, done, data).ok()?;
        done += count as u64;
        if count < data.len() {
            break;
        }
    }
    files.close(file).ok()?;
    Some(done)
}

/// Calls `f` with the path of everything in a directory, and whether it's one itself.
fn each(
    files: &mut Files,
    system: Open,
    directory: &Path,
    space: &mut [u8],
    mut f: impl FnMut(&mut Files, Path, bool) -> Option<()>,
) -> Option<()> {
    let open = flags::READ | flags::DIRECTORY;
    let open = files.open(system, directory.get(), open).ok()?;
    let mut place = 0;
    loop {
        let mut next = None;
        for entry in files.list(open, place, space).ok()?.clone() {
            next = Some(entry.place);
            if let Some(path) = directory.join(entry.name) {
                // Another call would use the same buffer, but these are in a copy.
                f(files, path, entry.is_directory)?;
            }
        }
        match next {
            Some(next) => place = next,
            None => break,
        }
    }
    files.close(open).ok()
}

/// The largest program.
fn find_largest(files: &mut Files, system: Open, space: &mut [u8]) -> Option<Path> {
    let mut largest = (0, Path::EMPTY);
    each(
        files,
        system,
        &Path::new(b"bin"),
        space,
        |files, path, _| {
            let size = files.status(system, path.get()).ok()?.size;
            if size > largest.0 {
                largest = (size, path);
            }
            Some(())
        },
    )?;
    Some(largest.1)
}

/// The first small files in all directories.
fn find_small(files: &mut Files, system: Open, room: &mut Room) -> Option<()> {
    let Room {
        data,
        small,
        directories,
    } = room;
    let add = |list: &mut List, path| {
        if let Some(free) = list.paths.get_mut(list.count) {
            *free = path;
            list.count += 1;
        }
    };
    add(directories, Path::new(b"share"));
    let mut next = 0;
    while next < directories.count {
        let directory = directories.paths[next];
        next += 1;
        // Room for a few names is enough, and then there is some left for the paths.
        let space = &mut data[..4 * entry::size(MAX_NAME)];
        each(
            files,
            system,
            &directory,
            space,
            |files, path, is_directory| {
                if is_directory {
                    add(directories, path);
                } else if files.status(system, path.get()).ok()?.size <= SMALL {
                    add(small, path);
                }
                Some(())
            },
        )?;
    }
    Some(())
}
