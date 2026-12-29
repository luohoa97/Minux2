//! The file with the list of users, and their homes.

use abi::Error;
use accounts_core::Accounts;
use alloc::{format, string::String, vec, vec::Vec};
use rt::{
    Endpoint,
    files::{BUFFER_SIZE, Failure, Files, MAX_NAME, Open, entry, flags},
};

/// Where the buffer goes that this shares with the file service. Nothing else in this
/// program uses these addresses, as `minux_libc` has its own.
const BUFFER: u64 = 0x5000_0000_0000;
const _: () = assert!(BUFFER.is_multiple_of(BUFFER_SIZE as u64));

const LIST: &[u8] = b"users";
/// The next list until it's whole.
const NEW: &[u8] = b"users.new";
/// The file can't be any longer.
const MAX_LIST: usize = 64 << 10;

pub struct Disk {
    files: Files,
    /// The directory with the list.
    own: Open,
    /// The one with all homes.
    homes: Open,
}

#[derive(Debug)]
pub enum Unreadable {
    Failed(Failure),
    /// The line that makes no sense.
    Damaged(usize),
}

impl Disk {
    /// Call this only once.
    pub fn new(own: Endpoint, homes: Endpoint, space: u64, memory: u64) -> Result<Self, Error> {
        // SAFETY: nothing else uses the addresses, and this runs once.
        let connected = unsafe { Files::connect(own, space, memory, BUFFER) };
        let (mut files, own) = connected.map_err(|_| Error::Disconnected)?;
        let homes = files.adopt(homes).map_err(|_| Error::Disconnected)?;
        Ok(Self { files, own, homes })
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

    /// Removes a home with everything in it.
    pub fn remove_home(&mut self, name: &str) -> Result<(), Failure> {
        // The deepest ones last, so that going backwards finds each one empty.
        let mut directories = vec![String::from(name)];
        let mut next = 0;
        while let Some(directory) = directories.get(next).cloned() {
            for (name, is_directory) in self.items(&directory)? {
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

    /// What is in a directory of a home, and whether each is a directory itself.
    fn items(&mut self, directory: &str) -> Result<Vec<(Vec<u8>, bool)>, Failure> {
        let how = flags::READ | flags::DIRECTORY;
        let open = self.files.open(self.homes, directory.as_bytes(), how)?;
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

impl core::fmt::Display for Unreadable {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        match self {
            Self::Failed(why) => f.write_str(&format!("{why:?}")),
            Self::Damaged(line) => write!(f, "line {line} makes no sense"),
        }
    }
}
