//! The file with the list of users, their homes, and their pictures.

use abi::Error;
use accounts_core::Accounts;
use alloc::{format, string::String, vec, vec::Vec};
use homes::{Cost, ENDING, Key, Problem, SIZE, file};
use rt::{
    Endpoint,
    accounts::FIRST_NUMBER,
    date_at_boot,
    files::{BUFFER_SIZE, Failure, Files, MAX_NAME, Open, entry, flags},
};

/// Where the buffer goes that this shares with the file service. Nothing else in this
/// program uses these addresses, as `minux_libc` has its own.
const BUFFER: u64 = 0x5000_0000_0000;
const _: () = assert!(BUFFER.is_multiple_of(BUFFER_SIZE as u64));

const LIST: &[u8] = b"users";
/// The next list until it's whole.
const NEW: &[u8] = b"users.new";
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
}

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
        })
    }

    /// A system without a list has one user. A list that can't be read isn't the same:
    /// then nobody may get in without a password.
    pub fn read(&mut self) -> Result<Accounts, Unreadable> {
        let list = match self.files.open(self.own, LIST, flags::READ) {
            Err(Failure::NotFound) => return Ok(Accounts::first()),
            result => result.map_err(Unreadable::Failed)?,
        };
        let mut bytes = vec![0; MAX_LIST];
        let length = self.files.read(list, 0, &mut bytes);
        let _ = self.files.close(list);
        bytes.truncate(length.map_err(Unreadable::Failed)?);
        let text = String::from_utf8(bytes).map_err(|_| Unreadable::Damaged(1))?;
        Accounts::read(&text).map_err(|problem| Unreadable::Damaged(problem.0))
    }

    /// Replaces the list as a whole, so that there is always an old or a new one.
    pub fn write(&mut self, accounts: &Accounts) -> Result<(), Failure> {
        let text = accounts.write();
        let how = flags::WRITE | flags::CREATE | flags::TRUNCATE;
        let new = self.files.open(self.own, NEW, how)?;
        let written = self.files.write(new, 0, text.as_bytes());
        let saved = self.files.save(new);
        self.files.close(new)?;
        saved?;
        if written?.0 != text.len() {
            return Err(Failure::NoSpace);
        }
        self.files.rename((self.own, NEW), (self.own, LIST))?;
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

    /// Makes an encrypted home. It gets its name last, so there is never half of one.
    pub fn make_container(&mut self, name: &str, password: &[u8]) -> Result<(), Problem> {
        let new = container(name) + ".new";
        let how = flags::READ | flags::WRITE | flags::CREATE | flags::TRUNCATE;
        let made = self.with_container(&new, how, |mut file| {
            file.files.resize(file.open, SIZE).map_err(failed)?;
            let time = date_at_boot().try_into().unwrap_or(u32::MAX);
            homes::create(&mut file, password, Cost::NORMAL, time, &mut file::random)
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
        made
    }

    /// The key for an encrypted home. This takes a moment and 64 MB of memory.
    pub fn unlock(&mut self, name: &str, password: &[u8]) -> Result<Key, Problem> {
        let how = flags::READ | flags::WRITE;
        self.with_container(&container(name), how, |mut file| {
            homes::unlock(&mut file, password)
        })
    }

    /// Wraps the same key with another password. The files stay as they are.
    pub fn change_password(&mut self, name: &str, old: &[u8], new: &[u8]) -> Result<(), Problem> {
        let how = flags::READ | flags::WRITE;
        self.with_container(&container(name), how, |mut file| {
            homes::change_password(&mut file, old, new, Cost::NORMAL, &mut file::random)
        })
    }

    /// Destroys the key first, so nobody can read what the disk still has of the files, not even
    /// with the password.
    pub fn remove_container(&mut self, name: &str) -> Result<(), Problem> {
        let path = container(name);
        let how = flags::READ | flags::WRITE;
        self.with_container(&path, how, |mut file| {
            homes::destroy(&mut file, &mut file::random)
        })?;
        let removed = self.files.remove_file(self.containers, path.as_bytes());
        removed.map_err(failed)
    }

    fn with_container<T>(
        &mut self,
        path: &str,
        how: u64,
        work: impl FnOnce(file::File<&mut Files>) -> Result<T, Problem>,
    ) -> Result<T, Problem> {
        let open = self.files.open(self.containers, path.as_bytes(), how);
        let open = open.map_err(failed)?;
        let files = &mut self.files;
        let result = work(file::File { files, open });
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
