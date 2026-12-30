//! The file with the list of users, their homes, and their pictures.

use abi::Error;
use accounts_core::{Accounts, Attempts};
use alloc::{format, string::String, vec, vec::Vec};
use homes::{BLOCKS, Cost, ENDING, Help, Keeper, Key, Problem, SECRET, SIZE, Secret, file};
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
        let mut names = self.items(all, ".")?;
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
        let path = container(name);
        let status = self.files.status(self.containers, path.as_bytes());
        !matches!(status, Err(Failure::NotFound))
    }

    /// Makes an encrypted home. It gets its name last, so there is never half of one. If there
    /// is a TPM, the home needs that, and also has a recovery key.
    pub fn make_container(
        &mut self,
        name: &str,
        password: &[u8],
    ) -> Result<Option<Recovery>, Problem> {
        let has_tpm = self.has_tpm()?;
        let recovery = new_recovery()?;
        let text = RecoveryText::new(recovery.text());
        let new = container(name) + ".new";
        let how = flags::READ | flags::WRITE | flags::CREATE | flags::TRUNCATE;
        let made = self.with_container(&new, how, |mut file, chip| {
            file.files.resize(file.open, SIZE).map_err(failed)?;
            let time = date_at_boot().try_into().unwrap_or(u32::MAX);
            let help = help(chip, has_tpm, &text[..]);
            let random = &mut file::random;
            homes::create(
                &mut file,
                BLOCKS,
                password,
                Cost::NORMAL,
                help,
                time,
                random,
            )
        });
        let made = made.and_then(|_key| {
            let (from, to) = (new.as_bytes(), container(name));
            let to = (self.containers, to.as_bytes());
            let renamed = self.files.rename((self.containers, from), to);
            renamed.map_err(failed)?;
            self.files.save(self.containers).map_err(failed)
        });
        if made.is_err() {
            let _ = self.files.remove_file(self.containers, new.as_bytes());
        }
        made.map(|()| has_tpm.then_some(recovery))
    }

    /// The key for an encrypted home. This takes a moment and 64 MB of memory. The password can
    /// also be the recovery key.
    pub fn unlock(&mut self, name: &str, password: &[u8]) -> Result<Key, Problem> {
        if let Some(text) = recovery_in(password)
            && let Ok(key) = self.unlock_with(name, &text[..], false)
        {
            return Ok(key);
        }
        self.unlock_with(name, password, true)
    }

    fn unlock_with(
        &mut self,
        name: &str,
        password: &[u8],
        may_ask_tpm: bool,
    ) -> Result<Key, Problem> {
        let how = flags::READ | flags::WRITE;
        self.with_container(&container(name), how, |mut file, chip| {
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
    pub fn needs_tpm(&mut self, name: &str) -> bool {
        let needs = self.with_container(&container(name), flags::READ, |mut file, _| {
            homes::has_keeper(&mut file)
        });
        needs.unwrap_or(false)
    }

    /// Wraps the same key with another password. The files stay as they are. From then on, the
    /// home needs the TPM if there is one, and gets a recovery key if it has none.
    pub fn change_password(
        &mut self,
        name: &str,
        old: &[u8],
        new: &[u8],
    ) -> Result<Option<Recovery>, Problem> {
        let has_tpm = self.has_tpm()?;
        let recovery = new_recovery()?;
        let text = RecoveryText::new(recovery.text());
        let typed = recovery_in(old);
        let typed = typed.filter(|text| self.unlock_with(name, &text[..], false).is_ok());
        let old = typed.as_ref().map_or(old, |text| &text[..]);
        let how = flags::READ | flags::WRITE;
        let is_new = self.with_container(&container(name), how, |mut file, chip| {
            let help = help(chip, has_tpm, &text[..]);
            let random = &mut file::random;
            homes::change_password(&mut file, old, new, Cost::NORMAL, help, random)
        })?;
        Ok(is_new.then_some(recovery))
    }

    /// Destroys the key first, so nobody can read what the disk still has of the files, not even
    /// with the password.
    pub fn remove_container(&mut self, name: &str) -> Result<(), Problem> {
        let path = container(name);
        let how = flags::READ | flags::WRITE;
        self.with_container(&path, how, |mut file, chip| {
            let chip = chip.as_mut().map(|chip| chip as _);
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
        // The deepest ones last, so that going backwards finds each one empty.
        let mut directories = vec![String::from(name)];
        let mut next = 0;
        while let Some(directory) = directories.get(next).cloned() {
            for (name, is_directory) in self.items(self.homes, &directory)? {
                let path = [directory.as_bytes(), b"/", &name].concat();
                match (is_directory, String::from_utf8(path)) {
                    (true, Ok(path)) => directories.push(path),
                    // Nothing on Minux makes such a name.
                    (true, Err(_)) => return Err(Failure::BadArgument),
                    (false, path) => {
                        let path = path.map_or_else(|e| e.into_bytes(), String::into_bytes);
                        self.files.remove_file(self.homes, &path)?;
                    }
                }
            }
            next += 1;
        }
        for directory in directories.iter().rev() {
            let path = directory.as_bytes();
            self.files.remove_directory(self.homes, path)?;
        }
        Ok(())
    }

    /// What is in a directory, and whether each is a directory itself.
    fn items(&mut self, at: Open, directory: &str) -> Result<Vec<(Vec<u8>, bool)>, Failure> {
        let how = flags::READ | flags::DIRECTORY;
        let open = self.files.open(at, directory.as_bytes(), how)?;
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

fn help<'a>(chip: &'a mut Option<Chip>, has_tpm: bool, recovery: &'a [u8]) -> Option<Help<'a>> {
    let keeper = chip.as_mut().filter(|_| has_tpm)?;
    Some(Help { keeper, recovery })
}

fn container(name: &str) -> String {
    [name, ENDING].concat()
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
