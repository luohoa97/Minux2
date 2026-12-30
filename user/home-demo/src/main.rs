//! For tests of an encrypted home. The argument picks what this does: it takes the place of the
//! login screen, or it's a program that works in the home.

#![no_std]
#![no_main]

extern crate alloc;

use alloc::vec;
use core::hint::black_box;
use linked_list_allocator::LockedHeap;
use rt::{
    Endpoint, Log, Message,
    accounts::{self, Accounts, Answer, HOME_KEY, Name},
    clock,
    files::{Files, Open, flags},
    service::EXTRAS,
};
use zeroize::Zeroize;

rt::entry!(main);

/// What init's service list grants.
const LOG: Log = Log(EXTRAS);
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;
/// The home.
const DIRECTORY: Endpoint = Endpoint(EXTRAS + 3);
/// One that isn't encrypted.
const PLAIN: Endpoint = Endpoint(EXTRAS + 4);
const WORKER_ACCOUNTS: u64 = EXTRAS + 5;
/// What the one has that logs in.
const ACCOUNTS: u64 = EXTRAS + 3;

/// Where buffers go. Nothing else here uses addresses like these.
const BUFFER: u64 = 0x10_0000_0000;
const SECOND_BUFFER: u64 = 0x11_0000_0000;
const THIRD_BUFFER: u64 = 0x12_0000_0000;

const USER: &str = "eve";
/// The password, but each letter is the one after the right one. The test looks for the real one
/// in the computer's memory, where this program is, too.
const SHIFTED: [u8; 13] = *b"dpssfdu!ipstf";

/// This file says that the other user was here since the computer started.
const LOGGED_OUT: &[u8] = b"logged-out";

/// Has the password only for as long as `use_it` runs.
fn with_password<T>(use_it: impl FnOnce(&[u8]) -> T) -> T {
    let mut password = black_box(SHIFTED).map(|byte| byte - 1);
    let result = use_it(&password);
    password.zeroize();
    result
}

/// The test looks for these on the disk and in the computer's memory.
const SECRET: &[u8] = b"nobody else reads this. ";
const SECRET_NAME: &[u8] = b"a-secret-name";

const ROOM: usize = 256 * 1024;

#[global_allocator]
static ALLOCATOR: LockedHeap = LockedHeap::empty();

fn main(what: usize) -> u64 {
    static mut ARENA: [u8; ROOM] = [0; ROOM];
    // SAFETY: this runs only once, and nothing else uses that.
    unsafe { ALLOCATOR.lock().init((&raw mut ARENA).cast(), ROOM) };
    let result = match what {
        0 => log_in(),
        1 => add_user().and_then(|()| use_home()),
        2 => add_user().and_then(|()| write_until_the_end()),
        3 => encrypt_mine(),
        4 => log_in_again(),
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

/// Tries a wrong password first.
fn log_in() -> Option<()> {
    if rt::start::variable(accounts::LOST_HOME).is_some() {
        LOG.line(format_args!("home-demo: the home can't open"))
            .ok()?;
        wait_for_the_end();
    }
    // SAFETY: nothing else uses these addresses.
    let (mut files, plain) = unsafe { Files::connect(PLAIN, SPACE, MEMORY, BUFFER) }.ok()?;
    if files.remove_file(plain, LOGGED_OUT).is_ok() {
        LOG.line(format_args!("home-demo: nobody logs in again"))
            .ok()?;
        wait_for_the_end();
    }
    let accounts = Accounts(Endpoint(ACCOUNTS));
    let user = Name::new(USER);
    let wrong = accounts.check(user, b"wrong horse").ok()?;
    expect("a wrong password", wrong == Answer::WrongPassword)?;
    let start = clock();
    let right = with_password(|password| accounts.check(user, password)).ok()?;
    expect("the password", right == Answer::Done)?;
    let time = clock() - start;
    LOG.line(format_args!("home-demo: unlocked in {time} ms"))
        .ok()?;
    accounts.enter().ok()?;
    wait_for_the_end()
}

/// Init ends this program once someone logs in or out.
fn wait_for_the_end() -> ! {
    loop {
        rt::sleep(1000);
    }
}

/// The first user makes the other one, and leaves.
fn add_user() -> Option<()> {
    let accounts = Accounts(Endpoint(WORKER_ACCOUNTS));
    let mut all = accounts.list();
    let me = all.find(|listed| listed.flags & accounts::flags::IS_HERE != 0)?;
    if me.user.name == Name::new(USER) {
        return Some(());
    }
    // Whoever adds users has a password.
    let first = accounts.add(Name::new(USER), b"", 0).ok()?.0;
    expect("a password first", first == Answer::SetPasswordFirst)?;
    accounts.set_password(b"", MINE).ok()?;
    let start = clock();
    let added = with_password(|password| accounts.add(Name::new(USER), password, 0)).ok()?;
    let time = clock() - start;
    let (added, recovery) = added;
    LOG.line(format_args!(
        "home-demo: added a user in {time} ms: {added:?}"
    ))
    .ok()?;
    if let Some(recovery) = recovery {
        // The test needs it to look for the key of the home.
        let text = recovery.text();
        let text = str::from_utf8(&text).ok()?;
        LOG.line(format_args!("home-demo: the recovery key is {text}"))
            .ok()?;
    }
    // What `logout` gets, which is good for nothing else.
    let only = Accounts(Endpoint(accounts.only_to_log_out().ok()?));
    let eve = only.add(Name::new("eve"), b"", 0).ok()?.0;
    expect("no new user", eve == Answer::NotAllowed)?;
    expect("no list", only.list().next().is_none())?;
    expect("no more of these", only.only_to_log_out().is_err())?;
    only.log_out().ok()?;
    wait_for_the_end()
}

/// The first user's password.
const MINE: &[u8] = b"battery staple";
const DEEP: &[u8] = b"one/two/three";
/// More than what's in it, which is only at the end.
const HOLE: u64 = 40 << 20;

/// The first user has files, and gets a password. That encrypts the files at the next login.
fn encrypt_mine() -> Option<()> {
    let accounts = Accounts(Endpoint(WORKER_ACCOUNTS));
    let mut all = accounts.list();
    let me = all.find(|listed| listed.flags & accounts::flags::IS_HERE != 0)?;
    // SAFETY: nothing else uses these addresses.
    let (mut files, home) = unsafe { Files::connect(DIRECTORY, SPACE, MEMORY, BUFFER) }.ok()?;
    let mut text = vec![0; STEP];
    for (i, byte) in text.iter_mut().enumerate() {
        *byte = SECRET[i % SECRET.len()];
    }
    let steps = LARGE / STEP;
    if me.flags & accounts::flags::HAS_PASSWORD == 0 {
        let new = flags::READ | flags::WRITE | flags::CREATE | flags::EXCLUSIVE;
        files.make_directory(home, b"one").ok()?;
        files.make_directory(home, b"one/two").ok()?;
        for (name, count, first) in [(DEEP, 1, 0), (b"large", steps, 0), (b"hole", 1, HOLE)] {
            let file = files.open(home, name, new).ok()?;
            for i in 0..count {
                let at = first + (i * STEP) as u64;
                let (count, _) = files.write(file, at, &text).ok()?;
                expect("all of a write", count == STEP)?;
            }
            files.save(file).ok()?;
            files.close(file).ok()?;
        }
        let (answer, recovery) = accounts.set_password(b"", MINE).ok()?;
        expect("a password", answer == Answer::Done && recovery.is_some())?;
        LOG.line(format_args!("home-demo: set a password")).ok()?;
        accounts.log_out().ok()?;
        wait_for_the_end()
    }
    expect("encrypted", me.flags & accounts::flags::ENCRYPTED != 0)?;
    let mut found = vec![0; STEP];
    for (name, count, first) in [(DEEP, 1, 0), (b"large", steps, 0), (b"hole", 1, HOLE)] {
        let file = files.open(home, name, flags::READ).ok()?;
        for i in 0..count {
            let at = first + (i * STEP) as u64;
            let count = files.read(file, at, &mut found).ok()?;
            expect("the same text", count == STEP && found == text)?;
        }
        let end = first + (count * STEP) as u64;
        expect("the end", files.read(file, end, &mut found).ok()? == 0)?;
        files.close(file).ok()?;
    }
    let none = accounts.set_password(MINE, b"").ok()?.0;
    expect("no way back", none == Answer::NeedsPassword)?;
    let (answer, recovery) = accounts.new_recovery(MINE).ok()?;
    expect("a recovery key", answer == Answer::Done)?;
    // Works in place of the password, and the one before doesn't any more.
    let first = recovery?.text();
    let (answer, recovery) = accounts.new_recovery(&first).ok()?;
    expect("another one", answer == Answer::Done && recovery.is_some())?;
    let old = accounts.new_recovery(&first).ok()?.0;
    expect("the old one", old == Answer::WrongPassword)?;
    LOG.line(format_args!("home-demo: all files are encrypted"))
        .ok()?;
    wait_for_the_end()
}

/// The first user does, once they have a password.
fn log_in_again() -> Option<()> {
    let accounts = Accounts(Endpoint(ACCOUNTS));
    let me = accounts.list().next()?.user.name;
    expect(
        "my password",
        accounts.check(me, MINE).ok()? == Answer::Done,
    )?;
    accounts.enter().ok()?;
    // Nobody else can ask for it.
    while let Some(percent) = accounts.moves().ok()? {
        expect("percent", percent <= 100)?;
        rt::sleep(500);
    }
    wait_for_the_end()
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
    // Only the file service gets the key.
    let request = Message {
        label: HOME_KEY,
        words: [1, 0, 0, 0],
    };
    let refused = Endpoint(WORKER_ACCOUNTS).call(request).ok()?.label;
    expect("no key", refused == Answer::NotAllowed as u64)?;
    // SAFETY: nothing else uses these addresses.
    let (mut files, plain) = unsafe { Files::connect(PLAIN, SPACE, MEMORY, THIRD_BUFFER) }.ok()?;
    let new = flags::WRITE | flags::CREATE;
    files.open(plain, LOGGED_OUT, new).ok()?;
    LOG.line(format_args!("home-demo: ready to log out")).ok()?;
    // The test looks at the memory now, and once more after that.
    rt::sleep(3000);
    Accounts(Endpoint(WORKER_ACCOUNTS)).log_out().ok()?;
    wait_for_the_end()
}

/// Files with a number in them, over and over, until the power goes out. Every one must be
/// whole after that, and none may be older than the last one that was saved.
fn write_until_the_end() -> Option<()> {
    const FILES: u32 = 7;
    const LARGEST: usize = 30_000;
    // SAFETY: nothing else uses these addresses.
    let (mut files, home) = unsafe { Files::connect(DIRECTORY, SPACE, MEMORY, BUFFER) }.ok()?;
    let mut text = vec![0; LARGEST];
    // Each has its number everywhere, so that a mix of two would show.
    let length = |number: u32| (number as usize * 7919 % (LARGEST - 4)).next_multiple_of(4) + 4;
    let name = |number: u32| [b'0' + (number % FILES) as u8];
    let mut last = 0;
    for i in 0..FILES {
        let Ok(file) = files.open(home, &name(i), flags::READ) else {
            continue;
        };
        let count = files.read(file, 0, &mut text).ok()?;
        let number = u32::from_le_bytes(*text.first_chunk()?);
        let right = text[..count].chunks(4).all(|c| *c == number.to_le_bytes());
        expect("a whole file", right && count == length(number))?;
        expect("its place", number % FILES == i)?;
        files.close(file).ok()?;
        last = last.max(number);
    }
    LOG.line(format_args!("home-demo: found {last}")).ok()?;
    let new = flags::READ | flags::WRITE | flags::CREATE | flags::TRUNCATE;
    for number in last + 1.. {
        let text = &mut text[..length(number)];
        for chunk in text.chunks_mut(4) {
            chunk.copy_from_slice(&number.to_le_bytes());
        }
        let file = files.open(home, b"new", new).ok()?;
        files.write(file, 0, text).ok()?;
        files.rename((home, b"new"), (home, &name(number))).ok()?;
        if number.is_multiple_of(5) {
            files.save(file).ok()?;
            LOG.line(format_args!("home-demo: saved {number}")).ok()?;
        }
        files.close(file).ok()?;
    }
    None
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
