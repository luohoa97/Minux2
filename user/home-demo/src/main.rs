//! For tests of an encrypted home. The argument picks what this does: it stands in for the
//! service with the accounts, which has the key, or it's a program that works in the home.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use homes::{Cost, ENDING, Failure, KEY, Key, Problem, SIZE, Storage};
use linked_list_allocator::LockedHeap;
use rt::{
    Endpoint, Log, Message, clock, date_at_boot,
    files::{self, Files, Open, flags},
    home::{HERE, HOME_KEY, PART, PARTS},
    random,
    service::{self, CALLS, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const LOG: Log = Log(EXTRAS);
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;
/// The directory with the containers, or the home.
const DIRECTORY: Endpoint = Endpoint(EXTRAS + 3);
/// One that isn't encrypted.
const PLAIN: Endpoint = Endpoint(EXTRAS + 4);

/// Where buffers go. Nothing else here uses addresses like these.
const BUFFER: u64 = 0x10_0000_0000;
const SECOND_BUFFER: u64 = 0x11_0000_0000;

const USER: &str = "me";
const PASSWORD: &[u8] = b"correct horse";

/// The test looks for these on the disk and in the computer's memory.
const SECRET: &[u8] = b"nobody else reads this. ";
const SECRET_NAME: &[u8] = b"a-secret-name";

const ROOM: usize = 1024 * 1024;

#[global_allocator]
static ALLOCATOR: LockedHeap = LockedHeap::empty();

fn main(what: usize) -> u64 {
    static mut ARENA: [u8; ROOM] = [0; ROOM];
    // SAFETY: this runs only once, and nothing else uses that.
    unsafe { ALLOCATOR.lock().init((&raw mut ARENA).cast(), ROOM) };
    let result = match what {
        0 => give_key(),
        1 => use_home(),
        _ => None,
    };
    result.is_none().into()
}

/// Says which check failed.
fn expect(what: &str, fine: bool) -> Option<()> {
    if !fine {
        let _ = LOG.line(format_args!("home-demo: FAILED: {what}"));
    }
    fine.then_some(())
}

struct Outer {
    files: Files,
    file: Open,
}

fn why(failure: files::Failure) -> Failure {
    match failure {
        files::Failure::NoSpace => Failure::Full,
        _ => Failure::Broken,
    }
}

impl Storage for Outer {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure> {
        match self.files.read(self.file, at, to).map_err(why)? {
            count if count == to.len() => Ok(()),
            _ => Err(Failure::Broken),
        }
    }

    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure> {
        match self.files.write(self.file, at, from).map_err(why)? {
            (count, _) if count == from.len() => Ok(()),
            _ => Err(Failure::Full),
        }
    }

    fn flush(&mut self) -> Result<(), Failure> {
        self.files.save(self.file).map_err(why)
    }
}

fn give_key() -> Option<()> {
    // SAFETY: nothing else uses these addresses.
    let connected = unsafe { Files::connect(DIRECTORY, SPACE, MEMORY, BUFFER) };
    let (mut files, homes) = connected.ok()?;
    let mut name = [0; USER.len() + ENDING.len()];
    name[..USER.len()].copy_from_slice(USER.as_bytes());
    name[USER.len()..].copy_from_slice(ENDING.as_bytes());

    let write = flags::READ | flags::WRITE;
    let (file, is_new) = match files.open(homes, &name, write) {
        Ok(file) => (file, false),
        Err(_) => {
            let file = files.open(homes, &name, write | flags::CREATE | flags::EXCLUSIVE);
            (file.ok()?, true)
        }
    };
    let mut storage = Outer { files, file };
    if is_new {
        let start = clock();
        storage.files.resize(file, SIZE).ok()?;
        let mut random = |to: &mut [u8]| random::fill(to).map_err(|_| Problem::NotRandom);
        let time = date_at_boot().try_into().unwrap_or(u32::MAX);
        let made = homes::create(&mut storage, PASSWORD, Cost::NONE, time, &mut random);
        if let Err(problem) = &made {
            let _ = LOG.line(format_args!("home-demo: no home: {problem:?}"));
        }
        made.ok()?;
        let time = clock() - start;
        LOG.line(format_args!("home-demo: made a home in {time} ms"))
            .ok()?;
    }
    let wrong = homes::unlock(&mut storage, b"wrong horse");
    expect(
        "a wrong password",
        wrong.err() == Some(Problem::WrongPassword),
    )?;
    let mut key = Some(homes::unlock(&mut storage, PASSWORD).ok()?);
    LOG.line(format_args!("home-demo: the password is right"))
        .ok()?;

    service::ready().ok()?;
    let mut next = CALLS.recv();
    while let Ok(request) = next {
        next = CALLS.reply_recv(answer(request.message, &mut key));
    }
    None
}

/// Has the name or half of the key. After the last part, nobody gets any.
fn answer(request: Message, key: &mut Option<Key>) -> Message {
    let part = request.words[0] as usize;
    let mut bytes = [0; PART];
    match (request.label, part, &*key) {
        (HOME_KEY, 0, Some(_)) => bytes[..USER.len()].copy_from_slice(USER.as_bytes()),
        (HOME_KEY, 1..PARTS, Some(key)) => {
            const { assert!(KEY == PART * (PARTS - 1)) };
            bytes.copy_from_slice(&key[(part - 1) * PART..][..PART]);
        }
        _ => return Message::default(),
    }
    if part == PARTS - 1 {
        *key = None;
    }
    let mut words = [0; 4];
    for (word, bytes) in words.iter_mut().zip(bytes.as_chunks().0) {
        *word = u64::from_le_bytes(*bytes);
    }
    Message { label: HERE, words }
}

/// How much one test of the speed writes and reads.
const LARGE: usize = 4 << 20;
const STEP: usize = 64 << 10;

fn use_home() -> Option<()> {
    // SAFETY: nothing else uses these addresses.
    let (mut files, home) = unsafe { Files::connect(DIRECTORY, SPACE, MEMORY, BUFFER) }.ok()?;
    let mut text = vec![0; 10_000];
    for (i, byte) in text.iter_mut().enumerate() {
        *byte = SECRET[i % SECRET.len()];
    }
    if let Ok(file) = files.open(home, SECRET_NAME, flags::READ) {
        let mut found = vec![0; 10_001];
        let length = files.read(file, 0, &mut found).ok()?;
        expect("the secret", found[..length] == text)?;
        LOG.line(format_args!("home-demo: the secret is still here"))
            .ok()?;
    } else {
        let new = flags::READ | flags::WRITE | flags::CREATE | flags::EXCLUSIVE;
        let file = files.open(home, SECRET_NAME, new).ok()?;
        files.write(file, 0, &text).ok()?;
        files.save(file).ok()?;
        LOG.line(format_args!("home-demo: wrote a secret")).ok()?;
        measure("encrypted", &mut files, home)?;
        // SAFETY: nothing else uses these addresses.
        let plain = unsafe { Files::connect(PLAIN, SPACE, MEMORY, SECOND_BUFFER) };
        let (mut files, plain) = plain.ok()?;
        measure("plain", &mut files, plain)?;
    }
    // The key is gone after the file service asked for it.
    let accounts = rt::names::look_up("accounts").ok()?;
    let request = Message {
        label: HOME_KEY,
        words: [1, 0, 0, 0],
    };
    let refused = accounts.call(request).ok()?.label != HERE;
    expect("nobody else gets the key", refused)
}

fn measure(what: &str, files: &mut Files, at: Open) -> Option<()> {
    static mut DATA: [u8; STEP] = [7; STEP];
    let data = &raw mut DATA;
    // SAFETY: only this function uses it, and it has no calls of itself.
    let data = unsafe { &mut *data };
    let new = flags::READ | flags::WRITE | flags::CREATE | flags::EXCLUSIVE;
    let file = files.open(at, b"large", new).ok()?;
    let start = clock();
    for i in 0..LARGE / STEP {
        let (count, _) = files.write(file, (i * STEP) as u64, data).ok()?;
        expect("all of a write", count == STEP)?;
    }
    files.save(file).ok()?;
    let write = clock() - start;
    let start = clock();
    for i in 0..LARGE / STEP {
        let count = files.read(file, (i * STEP) as u64, data).ok()?;
        expect("all of a read", count == STEP)?;
    }
    let read = clock() - start;
    let start = clock();
    for i in 0..50u8 {
        let name = [b's', b'0' + i / 10, b'0' + i % 10];
        let file = files.open(at, &name, new).ok()?;
        files.write(file, 0, &data[..1000]).ok()?;
        files.save(file).ok()?;
        files.close(file).ok()?;
        files.remove_file(at, &name).ok()?;
    }
    let small = clock() - start;
    files.close(file).ok()?;
    files.remove_file(at, b"large").ok()?;
    let line = format_args!(
        "home-demo: {what}: 4 MB written in {write} ms, read in {read} ms, 50 small files saved in {small} ms"
    );
    LOG.line(line).ok()
}
