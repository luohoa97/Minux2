//! The file with the list of users, their homes, and their pictures.

use abi::Error;
use accounts_core::{Accounts, Attempts, Home};
use alloc::{format, string::String, vec, vec::Vec};
use core::cell::RefCell;
use homes::{
    BLOCKS, CONTENTS, Container, Cost, ENDING, Filling, Help, Keeper, Key, Problem, SECRET, SIZE,
    Secret, Storage, WRITES_AT_ONCE, file,
};
use rt::{
    Endpoint,
    accounts::{FIRST_NUMBER, Recovery},
    clock, date_at_boot,
    files::{BUFFER_SIZE, Failure, Files, MAX_NAME, Open, entry, flags},
    tpm::{self, Tpm},
};
use zeroize::Zeroizing;

/// Where the buffer goes that this shares with the file service. Nothing else in this
/// program uses these addresses, as `minux_libc` has its own.
const BUFFER: u64 = 0x5000_0000_0000;
const _: () = assert!(BUFFER.is_multiple_of(BUFFER_SIZE as u64));

const LIST: &[u8] = b"users";
/// The next list until it's whole.
const NEW: &[u8] = b"users.new";
/// How many wrong passwords there were, and the next version of that until it's whole.
const WRONG: &[u8] = b"wrong";
const NEW_WRONG: &[u8] = b"wrong.new";
/// A picture that isn't whole yet. No user can have this name.
const UNFINISHED: &[u8] = b".new";
/// What a file with only the header of a container has behind the user's name. The home of that
/// user isn't encrypted yet, or its old files aren't all gone.
const MOVING: &str = ".moving";
/// How many blocks a home needs beside those of its files: for its tables and its journal, and
/// for lists of blocks.
const EXTRA_BLOCKS: u64 = 32 << 8;
const BLOCK: u64 = 4096;
/// A home has room for 49152 files and directories, and this is a bit less.
const MOST_FILES: usize = 49_000;
/// The file can't be any longer.
const MAX_LIST: usize = 64 << 10;

pub struct Disk {
    files: Files,
    /// The directory with the list.
    own: Open,
    /// The one with all homes that aren't encrypted.
    homes: Open,
    /// The one with the others, which are containers.
    containers: Open,
    /// The pictures to choose from, and the one of each user, by name. A system without a
    /// desktop has neither.
    pictures: Option<(Open, Open)>,
    /// The way to the driver of the TPM, which can also say that there is none.
    chip: Option<Chip>,
}

/// Has a part of the keys for encrypted homes.
struct Chip(Tpm);

fn refused(answer: tpm::Answer) -> Problem {
    match answer {
        tpm::Answer::Wrong => Problem::WrongPassword,
        tpm::Answer::LockedOut => Problem::TooOften,
        tpm::Answer::NoTpm | tpm::Answer::Missing => Problem::NoKeeper,
        tpm::Answer::Done | tpm::Answer::Failed => Problem::Broken,
    }
}

impl Keeper for Chip {
    fn keep(&mut self, answer: &Secret, secret: &Secret) -> Result<u32, Problem> {
        self.0.keep(answer, secret).map_err(refused)
    }

    fn get(&mut self, place: u32, answer: &Secret) -> Result<Secret, Problem> {
        let mut secret = Secret::new([0; SECRET]);
        self.0.get(place, answer, &mut secret).map_err(refused)?;
        Ok(secret)
    }

    fn forget(&mut self, place: u32) -> Result<(), Problem> {
        self.0.forget(place).map_err(refused)
    }
}

/// How a recovery key is as a password.
type RecoveryText = Zeroizing<[u8; Recovery::LENGTH]>;

#[derive(Debug)]
pub enum Unreadable {
    Failed(Failure),
    /// The line that makes no sense.
    Damaged(usize),
}

impl Disk {
    /// Call this only once.
    pub fn new(
        own: Endpoint,
        homes: Endpoint,
        containers: Endpoint,
        pictures: [Endpoint; 2],
        tpm: Option<Tpm>,
        space: u64,
        memory: u64,
    ) -> Result<Self, Error> {
        // SAFETY: nothing else uses the addresses, and this runs once.
        let connected = unsafe { Files::connect(own, space, memory, BUFFER) };
        let (mut files, own) = connected.map_err(|_| Error::Disconnected)?;
        let homes = files.adopt(homes).map_err(|_| Error::Disconnected)?;
        let containers = files.adopt(containers).map_err(|_| Error::Disconnected)?;
        let pictures = pictures.map(|directory| files.adopt(directory).ok());
        let pictures = pictures[0].zip(pictures[1]);
        Ok(Self {
            files,
            own,
            homes,
            containers,
            pictures,
            chip: tpm.map(Chip),
        })
    }

    /// Whether this computer has a TPM. If nobody knows, that's an error, and not a reason to
    /// do without.
    fn has_tpm(&self) -> Result<bool, Problem> {
        let there = self.chip.as_ref().map(|chip| chip.0.is_there());
        there.unwrap_or(Ok(false)).map_err(refused)
    }

    /// A system without a list has one user. A list that can't be read isn't the same:
    /// then nobody may get in without a password.
    pub fn read(&mut self) -> Result<Accounts, Unreadable> {
        let Some(bytes) = self.whole(LIST).map_err(Unreadable::Failed)? else {
            return Ok(Accounts::first());
        };
        let text = String::from_utf8(bytes).map_err(|_| Unreadable::Damaged(1))?;
        Accounts::read(&text).map_err(|problem| Unreadable::Damaged(problem.0))
    }

    /// Finds the homes that will be encrypted at the next login. The list doesn't have them,
    /// because older versions of Minux couldn't read it then.
    pub fn find_moving(&mut self, accounts: &mut Accounts) {
        let names: Vec<_> = accounts
            .all()
            .iter()
            .map(|a| (a.name.clone(), a.home))
            .collect();
        for (name, home) in names {
            // An encrypted one without its container is one that didn't get far enough, see
            // `take_back`. All old files are still there.
            if self.has_header(&name) && (home == Home::Plain || !self.has_container(&name)) {
                let _ = accounts.set_home(&name, Home::Moving);
            }
        }
    }

    pub fn write(&mut self, accounts: &Accounts) -> Result<(), Failure> {
        self.replace(LIST, NEW, &accounts.write())
    }

    /// The wrong passwords from before the start. Returns nothing if the file can't be read.
    pub fn read_wrong(&mut self) -> Option<Attempts> {
        let bytes = self.whole(WRONG).ok()?.unwrap_or_default();
        Attempts::read(str::from_utf8(&bytes).ok()?, clock())
    }

    /// When this returns, not even a power cut undoes it.
    pub fn write_wrong(&mut self, attempts: &Attempts) -> Result<(), Failure> {
        let text = attempts.write();
        if !text.is_empty() {
            return self.replace(WRONG, NEW_WRONG, &text);
        }
        // This also works if the disk is full.
        match self.files.remove_file(self.own, WRONG) {
            Err(Failure::NotFound) => Ok(()),
            result => result.and_then(|_| self.files.save(self.own)),
        }
    }

    /// What is in a file next to the list. Returns nothing if there is no such file.
    fn whole(&mut self, name: &[u8]) -> Result<Option<Vec<u8>>, Failure> {
        let file = match self.files.open(self.own, name, flags::READ) {
            Err(Failure::NotFound) => return Ok(None),
            result => result?,
        };
        let mut bytes = vec![0; MAX_LIST];
        let length = self.files.read(file, 0, &mut bytes);
        let _ = self.files.close(file);
        bytes.truncate(length?);
        Ok(Some(bytes))
    }

    /// Replaces a file as a whole, so that there is always an old or a new one.
    fn replace(&mut self, name: &[u8], new_name: &[u8], text: &str) -> Result<(), Failure> {
        let how = flags::WRITE | flags::CREATE | flags::TRUNCATE;
        let new = self.files.open(self.own, new_name, how)?;
        let written = self.files.write(new, 0, text.as_bytes());
        let saved = self.files.save(new);
        self.files.close(new)?;
        saved?;
        if written?.0 != text.len() {
            return Err(Failure::NoSpace);
        }
        self.files.rename((self.own, new_name), (self.own, name))?;
        self.files.save(self.own)
    }

    /// Gives a user a picture, unless they have one. Desktops look for it by the user's name,
    /// where AccountsService has them on Linux.
    pub fn give_picture(&mut self, name: &str, number: u32) -> Result<(), Failure> {
        let Some((all, given)) = self.pictures else {
            return Ok(());
        };
        if self.files.status(given, name.as_bytes()).is_ok() {
            return Ok(());
        }
        let mut names = self.items(all, b".")?;
        names.retain(|(name, is_directory)| !is_directory && name.ends_with(b".png"));
        names.sort();
        // The first users all get different ones.
        let place = number.saturating_sub(FIRST_NUMBER) as usize;
        let Some((picture, _)) = names.get(place % names.len().max(1)) else {
            return Ok(());
        };
        let picture = self.files.open(all, picture, flags::READ)?;
        let copied = self.copy(picture, given, name);
        self.files.close(picture)?;
        copied
    }

    /// The copy gets its name last, so there is never half of one.
    fn copy(&mut self, from: Open, directory: Open, name: &str) -> Result<(), Failure> {
        let how = flags::WRITE | flags::CREATE | flags::TRUNCATE;
        let to = self.files.open(directory, UNFINISHED, how)?;
        let mut room = vec![0; 16 << 10];
        let mut place = 0;
        let copied = loop {
            let length = match self.files.read(from, place, &mut room) {
                Ok(0) => break Ok(()),
                Ok(length) => length,
                Err(why) => break Err(why),
            };
            match self.files.write(to, place, &room[..length]) {
                Ok((written, _)) if written == length => place += length as u64,
                Ok(_) => break Err(Failure::NoSpace),
                Err(why) => break Err(why),
            }
        };
        self.files.close(to)?;
        copied?;
        let to = (directory, name.as_bytes());
        self.files.rename((directory, UNFINISHED), to)
    }

    pub fn remove_picture(&mut self, name: &str) {
        if let Some((_, given)) = self.pictures {
            // There may be none.
            let _ = self.files.remove_file(given, name.as_bytes());
        }
    }

    pub fn has_home(&mut self, name: &str) -> bool {
        // If the disk doesn't answer, making a home fails too.
        !matches!(
            self.files.status(self.homes, name.as_bytes()),
            Err(Failure::NotFound)
        )
    }

    pub fn make_home(&mut self, name: &str) -> Result<(), Failure> {
        self.files.make_directory(self.homes, name.as_bytes())
    }

    pub fn has_container(&mut self, name: &str) -> bool {
        self.has_file(&container(name))
    }

    /// Whether a home will be encrypted, or was, and some of the old files may still be there.
    pub fn has_header(&mut self, name: &str) -> bool {
        self.has_file(&header(name))
    }

    fn has_file(&mut self, path: &str) -> bool {
        let status = self.files.status(self.containers, path.as_bytes());
        !matches!(status, Err(Failure::NotFound))
    }

    /// Makes an encrypted home. If there is a TPM, the home needs that.
    pub fn make_container(&mut self, name: &str, password: &[u8]) -> Result<Recovery, Problem> {
        self.make(&container(name), SIZE, |file, help| {
            let time = date_at_boot().try_into().unwrap_or(u32::MAX);
            let random = &mut file::random;
            let help = Some(help);
            homes::create(file, BLOCKS, password, Cost::NORMAL, help, time, random)
        })
    }

    /// Gets ready to encrypt a home that is there already: makes the key and all ways to unlock
    /// it. The files stay where they are, see [`move_home`](Self::move_home).
    pub fn prepare_move(&mut self, name: &str, password: &[u8]) -> Result<Recovery, Problem> {
        // Someone would only notice at the next login otherwise.
        let items = self.tree(name).map_err(failed)?;
        self.check_room(&items)?;
        self.make(&header(name), CONTENTS, |file, help| {
            let random = &mut file::random;
            homes::create_header(file, password, Cost::NORMAL, Some(help), random)
        })
    }

    /// Makes a file with a key. It gets its name last, so there is never half of one.
    fn make(
        &mut self,
        path: &str,
        size: u64,
        create: impl FnOnce(&mut file::File<&mut Files>, Help) -> Result<Key, Problem>,
    ) -> Result<Recovery, Problem> {
        let has_tpm = self.has_tpm()?;
        let recovery = new_recovery()?;
        let text = RecoveryText::new(recovery.text());
        let new = format!("{path}.new");
        let how = flags::READ | flags::WRITE | flags::CREATE | flags::TRUNCATE;
        let made = self.with_container(&new, how, |mut file, chip| {
            file.files.resize(file.open, size).map_err(failed)?;
            create(&mut file, help(chip, has_tpm, &text[..]))
        });
        let made = made.and_then(|_key| self.name_container(&new, path));
        if made.is_err() {
            let _ = self.files.remove_file(self.containers, new.as_bytes());
        }
        made.map(|()| recovery)
    }

    fn name_container(&mut self, from: &str, to: &str) -> Result<(), Problem> {
        let at = self.containers;
        let renamed = self
            .files
            .rename((at, from.as_bytes()), (at, to.as_bytes()));
        renamed.map_err(failed)?;
        self.files.save(at).map_err(failed)
    }

    /// The key for a home, and whether it was the recovery key that opened it. This takes a
    /// moment and 64 MB of memory.
    pub fn unlock(
        &mut self,
        name: &str,
        home: Home,
        password: &[u8],
    ) -> Result<(Key, bool), Problem> {
        let path = key_file(name, home);
        if let Some(text) = recovery_in(password)
            && let Ok(key) = self.unlock_with(&path, &text[..], false)
        {
            return Ok((key, true));
        }
        Ok((self.unlock_with(&path, password, true)?, false))
    }

    fn unlock_with(
        &mut self,
        path: &str,
        password: &[u8],
        may_ask_tpm: bool,
    ) -> Result<Key, Problem> {
        let how = flags::READ | flags::WRITE;
        self.with_container(path, how, |mut file, chip| {
            let chip = chip.as_mut().filter(|_| may_ask_tpm);
            homes::unlock(&mut file, password, chip.map(|chip| chip as _))
        })
    }

    /// How many wrong passwords the TPM counted, and how many are too many.
    pub fn tpm_count(&self) -> Option<[u64; 2]> {
        self.chip.as_ref()?.0.wrong_answers().ok()
    }

    /// Whether an encrypted home needs the TPM. One from before there was a TPM doesn't, until
    /// its password changes.
    pub fn needs_tpm(&mut self, name: &str, home: Home) -> bool {
        let needs = self.with_container(&key_file(name, home), flags::READ, |mut file, _| {
            homes::has_keeper(&mut file)
        });
        needs.unwrap_or(false)
    }

    /// Wraps the same key with another password. The files stay as they are. From then on, the
    /// home needs the TPM if there is one, and gets a recovery key if it has none.
    pub fn change_password(
        &mut self,
        name: &str,
        home: Home,
        old: &[u8],
        new: &[u8],
    ) -> Result<Option<Recovery>, Problem> {
        let path = key_file(name, home);
        let has_tpm = self.has_tpm()?;
        let recovery = new_recovery()?;
        let text = RecoveryText::new(recovery.text());
        let typed = self.typed_recovery(&path, old);
        let old = typed.as_ref().map_or(old, |text| &text[..]);
        let how = flags::READ | flags::WRITE;
        let is_new = self.with_container(&path, how, |mut file, chip| {
            let help = Some(help(chip, has_tpm, &text[..]));
            let random = &mut file::random;
            homes::change_password(&mut file, old, new, Cost::NORMAL, help, random)
        })?;
        Ok(is_new.then_some(recovery))
    }

    /// Makes a new recovery key, and the old one opens nothing any more.
    pub fn change_recovery(
        &mut self,
        name: &str,
        home: Home,
        password: &[u8],
    ) -> Result<Recovery, Problem> {
        let path = key_file(name, home);
        let recovery = new_recovery()?;
        let text = RecoveryText::new(recovery.text());
        let typed = self.typed_recovery(&path, password);
        let password = typed.as_ref().map_or(password, |text| &text[..]);
        let how = flags::READ | flags::WRITE;
        self.with_container(&path, how, |mut file, chip| {
            let chip = chip.as_mut().map(|chip| chip as _);
            homes::change_recovery(&mut file, password, &text[..], chip, &mut file::random)
        })?;
        Ok(recovery)
    }

    /// The password in the way that a recovery key is written, if it's the right one.
    fn typed_recovery(&mut self, path: &str, password: &[u8]) -> Option<RecoveryText> {
        let typed = recovery_in(password);
        typed.filter(|text| self.unlock_with(path, &text[..], false).is_ok())
    }

    /// Copies a home into a new container, whose key is there since
    /// [`prepare_move`](Self::prepare_move), and compares both. Nobody may be logged in as this
    /// user. The old files stay, and count until the list of users says otherwise, so this can
    /// stop at any moment, and starts from the beginning the next time.
    ///
    /// It tells `on_the_way` now and then how much it did, in percent.
    pub fn move_home(
        &mut self,
        name: &str,
        key: &Key,
        on_the_way: &mut dyn FnMut(u64),
    ) -> Result<(), Problem> {
        // One that nobody used, from a time that was stopped.
        self.take_back(name)?;
        let items = self.tree(name).map_err(failed)?;
        self.check_room(&items)?;
        let new = container(name) + ".new";
        let moved = self.fill_container(name, &new, key, &items, on_the_way);
        let moved = moved.and_then(|()| self.name_container(&new, &container(name)));
        if moved.is_err() {
            let _ = self.files.remove_file(self.containers, new.as_bytes());
        }
        moved
    }

    /// Removes a container that nobody used yet. The old files still count then, also if the
    /// list of users has the change already: [`find_moving`](Self::find_moving) notices.
    pub fn take_back(&mut self, name: &str) -> Result<(), Problem> {
        let path = container(name);
        match self.files.remove_file(self.containers, path.as_bytes()) {
            Err(Failure::NotFound) => Ok(()),
            result => {
                result.map_err(failed)?;
                self.files.save(self.containers).map_err(failed)
            }
        }
    }

    fn fill_container(
        &mut self,
        name: &str,
        new: &str,
        key: &Key,
        items: &[Item],
        on_the_way: &mut dyn FnMut(u64),
    ) -> Result<(), Problem> {
        let at = self.containers;
        let header = self.files.open(at, header(name).as_bytes(), flags::READ);
        let header = header.map_err(failed)?;
        let how = flags::READ | flags::WRITE | flags::CREATE | flags::TRUNCATE;
        let filled = match self.files.open(at, new.as_bytes(), how) {
            Ok(open) => {
                let filled = self.fill(header, open, key, items, on_the_way);
                self.files.close(open).map_err(failed).and(filled)
            }
            Err(why) => Err(failed(why)),
        };
        self.files.close(header).map_err(failed).and(filled)
    }

    fn fill(
        &mut self,
        header: Open,
        open: Open,
        key: &Key,
        items: &[Item],
        on_the_way: &mut dyn FnMut(u64),
    ) -> Result<(), Problem> {
        let homes = self.homes;
        let time = date_at_boot().try_into().unwrap_or(u32::MAX);
        self.files.resize(open, SIZE).map_err(failed)?;
        let files = RefCell::new(&mut self.files);
        let shared = |open| Shared {
            files: &files,
            open,
        };
        homes::copy_header(&mut shared(header), &mut shared(open))?;
        homes::format(&mut shared(open), BLOCKS, key, time, &mut file::random)?;

        // Twice as much, because it's read again after that.
        let mut progress = Progress {
            all: 2 * items.iter().map(Item::work).sum::<u64>(),
            done: 0,
            tell: on_the_way,
        };
        let mut data = vec![0; WRITES_AT_ONCE];
        let mut slots = Filling::<Shared>::slots()?;
        let home = Container::open(shared(open), SIZE, key)?;
        let mut home = Filling::new(home, &mut slots, time)?;
        let mut numbers = vec![Filling::<Shared>::TOP];
        // The first one is the home itself.
        for item in &items[1..] {
            let directory = numbers[item.parent];
            let number = home.add(directory, item.name(), item.is_directory, item.mode)?;
            numbers.push(number);
            if !item.is_directory {
                let copy = |at, data: &[u8]| match data.iter().all(|byte| *byte == 0) {
                    // It takes no room like this.
                    true => Ok(()),
                    false => home.write(number, at, data),
                };
                item.read(&files, homes, &mut data, &mut progress, copy)?;
                home.resize(number, item.size)?;
            }
            progress.add(BLOCK);
        }
        home.save()?;
        drop(home);

        // What the disk has now, and not what this program remembers.
        let mut slots = Filling::<Shared>::slots()?;
        let home = Container::open(shared(open), SIZE, key)?;
        let mut home = Filling::new(home, &mut slots, time)?;
        for item in &items[1..] {
            let number = home.find(numbers[item.parent], item.name())?;
            if !item.is_directory {
                if home.size(number)? != item.size {
                    return Err(Problem::Damaged);
                }
                let compare = |at, data: &[u8]| match home.is(number, at, data)? {
                    true => Ok(()),
                    false => Err(Problem::Damaged),
                };
                item.read(&files, homes, &mut data, &mut progress, compare)?;
            }
            progress.add(BLOCK);
        }
        drop(home);
        self.files.save(open).map_err(failed)
    }

    /// Whether there is room for a second copy of these files.
    fn check_room(&mut self, items: &[Item]) -> Result<(), Problem> {
        let blocks = |item: &Item| item.size.div_ceil(BLOCK) + 1;
        let needed = items.iter().map(blocks).sum::<u64>();
        // One of 1024 for lists of blocks.
        let needed = needed + needed / 512 + EXTRA_BLOCKS;
        let [all, free, ..] = self.files.room(self.containers).map_err(failed)?;
        // Without a disk, nobody knows.
        let fits_disk = all == 0 || needed <= free;
        let fits_home = needed <= BLOCKS.into() && items.len() <= MOST_FILES;
        (fits_disk && fits_home).then_some(()).ok_or(Problem::Full)
    }

    /// Ends what [`move_home`](Self::move_home) began, once the list of users says that the home
    /// is encrypted: overwrites the old files, and removes them. If that stops at any moment, the
    /// next login goes on with it.
    pub fn remove_old(
        &mut self,
        name: &str,
        on_the_way: &mut dyn FnMut(u64),
    ) -> Result<(), Problem> {
        if self.has_home(name) {
            let items = self.tree(name).map_err(failed)?;
            let mut progress = Progress {
                all: 0,
                done: 0,
                tell: on_the_way,
            };
            let mut data = vec![0; WRITES_AT_ONCE];
            let zeros = vec![0; WRITES_AT_ONCE];
            for item in items.iter().filter(|item| !item.is_directory) {
                let how = flags::WRITE;
                let open = self
                    .files
                    .open(self.homes, &item.path, how)
                    .map_err(failed)?;
                let files = RefCell::new(&mut self.files);
                let wipe = |at, data: &[u8]| {
                    if data.iter().all(|byte| *byte == 0) {
                        return Ok(());
                    }
                    let mut file = Shared {
                        files: &files,
                        open,
                    };
                    Ok(file.write(at, &zeros[..data.len()])?)
                };
                let wiped = item.read(&files, self.homes, &mut data, &mut progress, wipe);
                self.files.close(open).map_err(failed).and(wiped)?;
            }
            // Before the disk may use their places for something else.
            self.files.save(self.homes).map_err(failed)?;
            self.remove_home(name).map_err(failed)?;
            self.files.save(self.homes).map_err(failed)?;
        }
        // The container has all of this too, so the TPM must keep its part.
        self.destroy(&header(name), false)
    }

    /// Forgets that a home should get encrypted. The files stay as they are.
    pub fn cancel_move(&mut self, name: &str) -> Result<(), Problem> {
        self.take_back(name)?;
        self.destroy(&header(name), true)
    }

    /// Destroys the key first, so nobody can read what the disk still has of the files, not even
    /// with the password.
    pub fn remove_container(&mut self, name: &str) -> Result<(), Problem> {
        self.destroy(&container(name), true)
    }

    fn destroy(&mut self, path: &str, also_in_tpm: bool) -> Result<(), Problem> {
        let how = flags::READ | flags::WRITE;
        self.with_container(path, how, |mut file, chip| {
            let chip = chip.as_mut().filter(|_| also_in_tpm).map(|chip| chip as _);
            homes::destroy(&mut file, chip, &mut file::random)
        })?;
        let removed = self.files.remove_file(self.containers, path.as_bytes());
        removed.map_err(failed)
    }

    fn with_container<T>(
        &mut self,
        path: &str,
        how: u64,
        work: impl FnOnce(file::File<&mut Files>, &mut Option<Chip>) -> Result<T, Problem>,
    ) -> Result<T, Problem> {
        let open = self.files.open(self.containers, path.as_bytes(), how);
        let open = open.map_err(failed)?;
        let files = &mut self.files;
        let result = work(file::File { files, open }, &mut self.chip);
        self.files.close(open).map_err(failed)?;
        result
    }

    /// Removes a home with everything in it.
    pub fn remove_home(&mut self, name: &str) -> Result<(), Failure> {
        // The deepest ones are last, so going backwards finds each directory empty.
        for item in self.tree(name)?.iter().rev() {
            match item.is_directory {
                true => self.files.remove_directory(self.homes, &item.path)?,
                false => self.files.remove_file(self.homes, &item.path)?,
            }
        }
        Ok(())
    }

    /// Everything in a home that isn't encrypted. The first one is the home itself, and each
    /// directory comes before what is in it.
    fn tree(&mut self, name: &str) -> Result<Vec<Item>, Failure> {
        let mut all = vec![Item {
            path: name.into(),
            name_at: 0,
            parent: 0,
            is_directory: true,
            size: 0,
            mode: 0,
        }];
        let mut next = 0;
        while let Some(directory) = all.get(next) {
            if directory.is_directory {
                let start = directory.path.clone();
                for (name, is_directory) in self.items(self.homes, &start)? {
                    let path = [&start, &b"/"[..], &name].concat();
                    let status = self.files.status(self.homes, &path)?;
                    all.push(Item {
                        name_at: start.len() + 1,
                        path,
                        parent: next,
                        is_directory,
                        size: if is_directory { 0 } else { status.size },
                        mode: status.mode,
                    });
                }
            }
            next += 1;
        }
        Ok(all)
    }

    /// What is in a directory, and whether each is a directory itself.
    fn items(&mut self, at: Open, directory: &[u8]) -> Result<Vec<(Vec<u8>, bool)>, Failure> {
        let how = flags::READ | flags::DIRECTORY;
        let open = self.files.open(at, directory, how)?;
        let mut all = Vec::new();
        let mut room = vec![0; 16 * entry::size(MAX_NAME)];
        let mut place = 0;
        let result = loop {
            let found = match self.files.list(open, place, &mut room) {
                Ok(found) => found,
                Err(why) => break Err(why),
            };
            let before = all.len();
            for item in found {
                place = item.place;
                all.push((item.name.to_vec(), item.is_directory));
            }
            if all.len() == before {
                break Ok(all);
            }
        };
        self.files.close(open)?;
        result
    }
}

fn new_recovery() -> Result<Recovery, Problem> {
    let mut key = [0; 16];
    file::random(&mut key)?;
    Ok(Recovery(key))
}

/// The recovery key that someone typed as a password, if it can be one.
fn recovery_in(password: &[u8]) -> Option<RecoveryText> {
    Some(RecoveryText::new(Recovery::read(password)?.text()))
}

fn help<'a>(chip: &'a mut Option<Chip>, has_tpm: bool, recovery: &'a [u8]) -> Help<'a> {
    let keeper = chip.as_mut().filter(|_| has_tpm);
    Help {
        keeper: keeper.map(|chip| chip as _),
        recovery,
    }
}

/// A file or directory in a home that isn't encrypted.
struct Item {
    /// From the directory with all homes.
    path: Vec<u8>,
    /// Where its own name starts in there.
    name_at: usize,
    /// Which one in the list has this one in it.
    parent: usize,
    is_directory: bool,
    size: u64,
    mode: u16,
}

impl Item {
    fn name(&self) -> &[u8] {
        &self.path[self.name_at..]
    }

    /// How long it takes to copy, more or less.
    fn work(&self) -> u64 {
        self.size + BLOCK
    }

    /// Hands all of a file to `use_it`, in parts.
    fn read(
        &self,
        files: &RefCell<&mut Files>,
        homes: Open,
        data: &mut [u8],
        progress: &mut Progress,
        mut use_it: impl FnMut(u64, &[u8]) -> Result<(), Problem>,
    ) -> Result<(), Problem> {
        let open = files.borrow_mut().open(homes, &self.path, flags::READ);
        let open = open.map_err(failed)?;
        let mut read = || {
            for at in (0..self.size).step_by(data.len()) {
                let part = (self.size - at).min(data.len() as u64) as usize;
                let part = &mut data[..part];
                let length = files.borrow_mut().read(open, at, part).map_err(failed)?;
                if length != part.len() {
                    return Err(Problem::Broken);
                }
                use_it(at, part)?;
                progress.add(length as u64);
            }
            Ok(())
        };
        let result = read();
        files.borrow_mut().close(open).map_err(failed)?;
        result
    }
}

struct Progress<'a> {
    all: u64,
    done: u64,
    tell: &'a mut dyn FnMut(u64),
}

impl Progress<'_> {
    fn add(&mut self, more: u64) {
        self.done += more;
        let percent = (100 * self.done).checked_div(self.all);
        (self.tell)(percent.unwrap_or(100).min(100));
    }
}

/// An open container, for when others use the same connection meanwhile.
struct Shared<'a, 'b> {
    files: &'a RefCell<&'b mut Files>,
    open: Open,
}

impl Shared<'_, '_> {
    fn with<T>(&self, work: impl FnOnce(file::File<&mut Files>) -> T) -> T {
        work(file::File {
            files: &mut **self.files.borrow_mut(),
            open: self.open,
        })
    }
}

impl Storage for Shared<'_, '_> {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), homes::Failure> {
        self.with(|mut file| file.read(at, to))
    }

    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), homes::Failure> {
        self.with(|mut file| file.write(at, from))
    }

    fn flush(&mut self) -> Result<(), homes::Failure> {
        self.with(|mut file| file.flush())
    }
}

fn container(name: &str) -> String {
    [name, ENDING].concat()
}

fn header(name: &str) -> String {
    [name, MOVING].concat()
}

/// The file with the key for a home, which it doesn't have if it stays plain.
fn key_file(name: &str, home: Home) -> String {
    match home {
        Home::Plain | Home::Moving => header(name),
        Home::Encrypted => container(name),
    }
}

fn failed(failure: Failure) -> Problem {
    match failure {
        Failure::NoSpace => Problem::Full,
        _ => Problem::Broken,
    }
}

impl core::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::Failed(why) => f.write_str(&format!("{why:?}")),
            Self::Damaged(line) => write!(f, "line {line} makes no sense"),
        }
    }
}
