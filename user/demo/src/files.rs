//! Clients of the file service.

use crate::{LOG, MEMORY, SPACE};
use abi::{Error, FRAME_SIZE, rights};
use rt::{
    Endpoint, Message,
    files::{BUFFER_SIZE, CONNECT, END, Failure, Files, MAX_NAME, Open, entry, flags},
    loader::add_tables,
    names::look_up,
    object::{make_region, reset, unmap},
    service::EXTRAS,
};

/// The directories that init's service list grants.
const SYSTEM: Endpoint = Endpoint(EXTRAS + 3);
const SETTINGS: Endpoint = Endpoint(EXTRAS + 4);
const TEMPORARY: Endpoint = Endpoint(EXTRAS + 5);
const MISSING: Endpoint = Endpoint(EXTRAS + 6);

/// Where buffers go. Nothing else here uses addresses like these.
const FIRST: u64 = 0x10_0000_0000;
const SECOND: u64 = FIRST + BUFFER_SIZE as u64;

const RELEASE: &[u8] = include_bytes!("../../../image/usr/lib/os-release");

/// More than fits in the buffer at once.
const LARGE: usize = 70_000;

/// Says which check failed.
fn expect(what: &str, fine: bool) -> Option<()> {
    if !fine {
        let _ = LOG.line(format_args!("demo: FAILED: {what}"));
    }
    fine.then_some(())
}

fn connect(grant: Endpoint, memory: u64, address: u64) -> Result<(Files, Open), Failure> {
    // SAFETY: the callers pick addresses that nothing uses, or not any more.
    unsafe { Files::connect(grant, SPACE, memory, address) }
}

pub fn use_everything() -> Option<()> {
    let (mut files, system) = connect(SYSTEM, MEMORY, FIRST).ok()?;
    let mut text = [0; 1000];
    let release = files.open(system, b"lib/os-release", flags::READ).ok()?;
    let length = files.read(release, 0, &mut text).ok()?;
    expect("a file from the image", text[..length] == *RELEASE)?;
    let result = files.open(system, b"new", flags::WRITE | flags::CREATE);
    expect(
        "the system can't change",
        result == Err(Failure::NotAllowed),
    )?;
    let result = files.open(system, b"../etc/hostname", flags::READ);
    expect("no way out", result == Err(Failure::NotAllowed))?;
    LOG.line(format_args!("demo: read the system")).ok()?;

    let settings = files.adopt(SETTINGS).ok()?;
    let temporary = files.adopt(TEMPORARY).ok()?;
    let result = files.adopt(MISSING);
    expect("a missing directory", result == Err(Failure::Unreachable))?;
    write_and_move(&mut files, settings, temporary)?;
    LOG.line(format_args!("demo: wrote and moved a file"))
        .ok()?;
    share(&mut files, temporary)?;
    LOG.line(format_args!("demo: shared a file")).ok()?;
    come_and_go(&mut files, temporary)?;
    LOG.line(format_args!("demo: came and went")).ok()?;
    fill_up(&mut files, temporary)?;
    LOG.line(format_args!("demo: filled it up")).ok()
}

/// A pattern that is different in every page.
fn pattern(i: usize) -> u8 {
    (i ^ i >> 8 ^ i >> 12) as u8
}

fn write_and_move(files: &mut Files, settings: Open, temporary: Open) -> Option<()> {
    static mut BYTES: [u8; LARGE] = [0; LARGE];
    let bytes = &raw mut BYTES;
    // SAFETY: this function runs once, and nothing else uses it.
    let bytes = unsafe { &mut *bytes };
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = pattern(i);
    }
    files.make_directory(temporary, b"work").ok()?;
    let new = flags::READ | flags::WRITE | flags::CREATE | flags::EXCLUSIVE;
    let file = files.open(temporary, b"work/large", new).ok()?;
    let result = files.write(file, 0, bytes);
    expect("write", result == Ok((LARGE, LARGE as u64)))?;
    let result = files.write(file, END, b"end");
    expect("append", result == Ok((3, LARGE as u64 + 3)))?;
    bytes.fill(0);
    expect("read", files.read(file, 0, bytes) == Ok(LARGE))?;
    let same = bytes.iter().enumerate().all(|(i, b)| *b == pattern(i));
    expect("the same bytes", same)?;
    let mut end = [0; 10];
    let count = files.read(file, LARGE as u64 - 1, &mut end).ok()?;
    let expected = [pattern(LARGE - 1), b'e', b'n', b'd'];
    expect("the end", end[..count] == expected)?;

    // To another directory that was handed over.
    let from = (temporary, &b"work/large"[..]);
    files.rename(from, (settings, b"large")).ok()?;
    let gone = files.status(temporary, b"work/large");
    expect("moved away", gone == Err(Failure::NotFound))?;
    let status = files.status(settings, b"large").ok()?;
    expect("moved here", status.size == LARGE as u64 + 3)?;
    expect("still open", files.status(file, b"") == Ok(status))?;
    let mut space = [0; entry::size(MAX_NAME)];
    let mut entries = files.list(settings, 0, &mut space).ok()?;
    let mut is_next = |name: &[u8]| entries.next().is_some_and(|entry| entry.name == name);
    let names = [
        &b"fonts"[..],
        b"hatpak",
        b"hostname",
        b"nanorc",
        b"xdg",
        b"large",
    ];
    let right = names.into_iter().all(&mut is_next) && entries.next().is_none();
    expect("the list", right)?;
    files.remove_directory(temporary, b"work").ok()?;
    files.remove_file(settings, b"large").ok()?;
    files.close(file).ok()
}

/// Hands a file to someone else, which is only another connection here.
fn share(files: &mut Files, temporary: Open) -> Option<()> {
    let new = flags::READ | flags::WRITE | flags::CREATE;
    let file = files.open(temporary, b"shared", new).ok()?;
    files.write(file, 0, b"for you").ok()?;
    let grant = files.share(file, rights::READ).ok()?;
    let (mut others, theirs) = connect(grant, MEMORY, SECOND).ok()?;
    let result = others.write(theirs, 0, b"mine");
    expect("only to read", result == Err(Failure::NotAllowed))?;
    files.remove_file(temporary, b"shared").ok()?;
    files.close(file).ok()?;
    let mut text = [0; 20];
    let result = others.read(theirs, 0, &mut text);
    expect("it stays while it's open", result == Ok(7))?;
    expect("its contents", text[..7] == *b"for you")?;
    others.close(theirs).ok()?;
    let result = grant.call(Message {
        label: CONNECT,
        ..Message::default()
    });
    let refused = result.is_ok_and(|reply| reply.label == Failure::BadArgument as u64);
    expect("a connection without a notification", refused)
}

/// Connects more often than there is room, like many programs that end without a
/// word. Each has a file open that nobody else can reach.
fn come_and_go(files: &mut Files, temporary: Open) -> Option<()> {
    let grant = files.share(temporary, rights::READ | rights::WRITE).ok()?;
    let region = make_region(MEMORY, 8).ok()?;
    let start = SECOND + BUFFER_SIZE as u64;
    add_tables(MEMORY, SPACE, start).ok()?;
    for _ in 0..100 {
        let (mut others, directory) = connect(grant, region, start).ok()?;
        let new = flags::WRITE | flags::CREATE;
        let file = others.open(directory, b"left", new).ok()?;
        others.write(file, 0, &[1; 5000]).ok()?;
        others.remove_file(directory, b"left").ok()?;
        for page in (0..BUFFER_SIZE as u64).step_by(FRAME_SIZE as usize) {
            // SAFETY: `others` isn't used any more.
            unsafe { unmap(SPACE, start + page) }.ok()?;
        }
        reset(region).ok()?;
    }
    Some(())
}

fn fill_up(files: &mut Files, temporary: Open) -> Option<()> {
    let new = flags::READ | flags::WRITE | flags::CREATE;
    for _ in 0..2 {
        let file = files.open(temporary, b"full", new).ok()?;
        let failure = loop {
            match files.write(file, END, &[7; 16 * 1024]) {
                Ok(_) => {}
                Err(failure) => break failure,
            }
        };
        expect("no space", failure == Failure::NoSpace)?;
        let size = files.status(file, b"").ok()?.size;
        expect("megabytes fit", size > 10 << 20)?;
        files.remove_file(temporary, b"full").ok()?;
        files.close(file).ok()?;
    }
    Some(())
}

/// Leaves something on the disk, or finds what an earlier run left there.
pub fn use_disk() -> Option<()> {
    // Its two directories are in the places of the first two.
    let (mut files, users) = connect(SYSTEM, MEMORY, FIRST).ok()?;
    let settings = files.adopt(SETTINGS).ok()?;
    let new = flags::READ | flags::WRITE | flags::CREATE | flags::EXCLUSIVE;
    let mut text = [0; 5000];
    if let Ok(note) = files.open(users, b"neil/note", flags::READ) {
        let length = files.read(note, 0, &mut text).ok()?;
        let right = length == text.len() && text.iter().enumerate().all(|(i, b)| *b == pattern(i));
        expect("the note", right)?;
        let gone = files.status(users, b"draft");
        expect("the draft", gone == Err(Failure::NotFound))?;
        let name = files.open(settings, b"hostname", flags::READ).ok()?;
        let length = files.read(name, 0, &mut text).ok()?;
        expect("the new name", text[..length] == *b"Minux\n")?;
        return LOG.line(format_args!("demo: the note is still here")).ok();
    }
    for (i, byte) in text.iter_mut().enumerate() {
        *byte = pattern(i);
    }
    files.make_directory(users, b"neil").ok()?;
    let draft = files.open(users, b"draft", new).ok()?;
    files.write(draft, 0, &text).ok()?;
    let result = files.rename((users, b"draft"), (settings, b"draft"));
    if result.is_ok() {
        return LOG.line(format_args!("demo: there is only memory")).ok();
    }
    expect("no way off the disk", result == Err(Failure::Elsewhere))?;
    files
        .rename((users, b"draft"), (users, b"neil/note"))
        .ok()?;
    // Only changes the first letter.
    let write = flags::READ | flags::WRITE;
    let name = files.open(settings, b"hostname", write).ok()?;
    files.write(name, 0, b"M").ok()?;
    files.save(name).ok()?;
    LOG.line(format_args!("demo: left a note")).ok()
}

/// Crashes the driver of the disk while that writes. Init then starts this program
/// again, too.
pub fn crash_disk() -> Option<()> {
    let (mut files, users) = connect(SYSTEM, MEMORY, FIRST).ok()?;
    let new = flags::READ | flags::WRITE | flags::CREATE | flags::EXCLUSIVE;
    let mut text = [0; 20];
    if let Ok(file) = files.open(users, b"before", flags::READ) {
        let length = files.read(file, 0, &mut text).ok()?;
        expect("the file from before", text[..length] == *b"safe")?;
        let file = files.open(users, b"after", new).ok()?;
        files.write(file, 0, b"works").ok()?;
        return LOG.line(format_args!("demo: nothing is lost")).ok();
    }
    let file = files.open(users, b"before", new).ok()?;
    files.write(file, 0, b"safe").ok()?;
    files.save(file).ok()?;
    let file = files.open(users, b"crash", new).ok()?;
    LOG.line(format_args!("demo: crashing the driver")).ok()?;
    files.write(file, 0, rt::disk::CRASH).ok()?;
    let result = files.save(file);
    expect("a crash", result.is_err())
}

/// Replaces files again and again until the computer stops. After a restart, all of them
/// must be complete, and none older than what was saved.
pub fn write_until_the_end() -> Option<()> {
    const FILES: u32 = 7;
    const LARGEST: usize = 30_000;
    let (mut files, users) = connect(SYSTEM, MEMORY, FIRST).ok()?;
    static mut TEXT: [u8; LARGEST] = [0; LARGEST];
    let text = &raw mut TEXT;
    // SAFETY: only this function uses it, and it runs once.
    let text = unsafe { &mut *text };
    // Each has its number everywhere, so that a mix of two would show.
    let length = |number: u32| (number as usize * 7919 % LARGEST).next_multiple_of(4) + 4;
    let name = |number: u32| [b'0' + (number % FILES) as u8];

    let mut last = 0;
    for i in 0..FILES {
        let Ok(file) = files.open(users, &name(i), flags::READ) else {
            continue;
        };
        let count = files.read(file, 0, text).ok()?;
        let number = u32::from_le_bytes(*text.first_chunk()?);
        let right = text[..count].chunks(4).all(|c| *c == number.to_le_bytes());
        expect(
            "a whole file",
            right && count == length(number).min(LARGEST),
        )?;
        expect("its place", number % FILES == i)?;
        files.close(file).ok()?;
        last = last.max(number);
    }
    // The one that it wrote last.
    LOG.line(format_args!("demo: found {last}")).ok()?;
    let new = flags::READ | flags::WRITE | flags::CREATE | flags::TRUNCATE;
    for number in last + 1.. {
        let text = &mut text[..length(number).min(LARGEST)];
        for chunk in text.chunks_mut(4) {
            chunk.copy_from_slice(&number.to_le_bytes());
        }
        let file = files.open(users, b"new", new).ok()?;
        files.write(file, 0, text).ok()?;
        files.rename((users, b"new"), (users, &name(number))).ok()?;
        if number.is_multiple_of(5) {
            files.save(file).ok()?;
            LOG.line(format_args!("demo: saved {number}")).ok()?;
        }
        files.close(file).ok()?;
    }
    None
}

/// Only has the settings, and only to read. `SYSTEM` is where its one directory is.
pub fn only_read_settings() -> Option<()> {
    let (mut files, settings) = connect(SYSTEM, MEMORY, FIRST).ok()?;
    let mut name = [0; 20];
    let file = files.open(settings, b"hostname", flags::READ).ok()?;
    let length = files.read(file, 0, &mut name).ok()?;
    expect("the name", name[..length] == *b"minux\n")?;
    for (path, wanted) in [
        (&b"hostname"[..], flags::WRITE),
        (b"new", flags::WRITE | flags::CREATE),
        (b"../usr/lib/os-release", flags::READ),
        (b"../var", flags::READ),
    ] {
        let result = files.open(settings, path, wanted);
        expect("nothing else", result == Err(Failure::NotAllowed))?;
    }
    // The service itself, without a directory, is good for nothing.
    let service = look_up("files").ok()?;
    let result = connect(service, MEMORY, SECOND).map(|_| ());
    expect("no directory", result == Err(Failure::NotAllowed))?;
    // Only init's own capability can ask for more.
    let result = rt::files::grant(service, "/var", rights::READ, core::num::NonZeroU32::MAX);
    expect("no grants", result == Ok::<_, Error>(None))?;
    LOG.line(format_args!("demo: only saw the settings")).ok()
}

/// Something changed one of the files in `/usr`, behind the back of the file service.
pub fn read_damaged() -> Option<()> {
    let (mut files, system) = connect(SYSTEM, MEMORY, FIRST).ok()?;
    let release = files.open(system, b"lib/os-release", flags::READ).ok()?;
    let mut text = [0; 1000];
    let result = files.read(release, 0, &mut text);
    expect("an error", result == Err(Failure::Broken))?;
    expect("nothing to see", text == [0; 1000])?;
    LOG.line(format_args!("demo: the damage didn't get through"))
        .ok()
}

/// The test adds a line with the version to one of the files.
pub fn read_version() -> Option<()> {
    let (mut files, system) = connect(SYSTEM, MEMORY, FIRST).ok()?;
    let release = files.open(system, b"lib/os-release", flags::READ).ok()?;
    let mut text = [0; 1000];
    let length = files.read(release, 0, &mut text).ok()?;
    let text = str::from_utf8(&text[..length]).ok()?;
    let version = text.lines().find(|line| line.starts_with("VERSION="));
    expect("a version", version.is_some())?;
    LOG.line(format_args!("demo: {}", version?)).ok()
}
