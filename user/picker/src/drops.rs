//! What people drag from one window to another. The program that they drag from hands over its
//! own grants, so it can't give away more than it has, and the picker's own access to the user's
//! directory only serves to check that a file is the one that it claims to be.

use crate::home::Home;
use alloc::{collections::VecDeque, string::String, vec::Vec};
use rt::{
    Endpoint,
    files::Failure,
    object::delete,
    picker::{MAX_GIVEN, SHORT},
    random,
};

/// How many drags can wait for the other program. It asks at once, so that's only for programs
/// that never do.
const MAX_WAITING: usize = 8;

/// How long a path can be, in bytes.
const MAX_PATH: usize = 1024;

/// A file or directory on its way.
pub struct Given {
    /// Where the program that gave it has it.
    pub path: Vec<u8>,
    /// If someone picked it, its number and the path from the user's own directory.
    pub picked: Option<(u64, String)>,
    /// With everything that the program which gave it can do.
    pub all: Option<Endpoint>,
    /// Only to read.
    pub read: Option<Endpoint>,
}

impl Drop for Given {
    fn drop(&mut self) {
        for grant in [self.all.take(), self.read.take()].into_iter().flatten() {
            let _ = delete(grant.0);
        }
    }
}

/// What one program gives and gets.
#[derive(Default)]
pub struct Hands {
    path: Vec<u8>,
    given: Vec<Given>,
    received: VecDeque<Given>,
}

impl Hands {
    /// Adds to the path of the next file. Returns whether that's fine.
    pub fn say(&mut self, part: &[u8]) -> bool {
        let fits = self.path.len() + part.len() <= MAX_PATH;
        if fits {
            self.path.extend(part);
        }
        fits
    }

    /// Takes the path that was said, for the file that comes now.
    pub fn path(&mut self) -> Vec<u8> {
        core::mem::take(&mut self.path)
    }

    pub fn has_room(&self) -> bool {
        self.given.len() < MAX_GIVEN
    }

    pub fn give(&mut self, given: Given) {
        self.given.push(given);
    }

    pub fn receive(&mut self, files: Vec<Given>) {
        self.received = files.into();
    }

    /// A part of the path of what comes next.
    pub fn next_path(&self, start: usize) -> &[u8] {
        let path = self.received.front().map_or(&[][..], |given| &given.path);
        let start = start.min(path.len());
        &path[start..path.len().min(start + SHORT)]
    }

    pub fn next(&mut self) -> Option<Given> {
        self.received.pop_front()
    }
}

/// What was given and not received yet, with the keys.
#[derive(Default)]
pub struct Waiting(VecDeque<([u64; 4], Vec<Given>)>);

impl Waiting {
    /// Returns a key that nobody can guess for what the program gave, if that's anything.
    pub fn add(&mut self, from: &mut Hands) -> Option<[u64; 4]> {
        let files = core::mem::take(&mut from.given);
        if files.is_empty() {
            return None;
        }
        let mut bytes = [0; 32];
        random::fill(&mut bytes).ok()?;
        let parts = bytes.as_chunks().0;
        let key = core::array::from_fn(|i| u64::from_le_bytes(parts[i]));
        if self.0.len() == MAX_WAITING {
            self.0.pop_front();
        }
        self.0.push_back((key, files));
        Some(key)
    }

    /// Works once for each key.
    pub fn take(&mut self, key: [u64; 4]) -> Option<Vec<Given>> {
        let place = self.0.iter().position(|(other, _)| *other == key)?;
        self.0.remove(place).map(|(_, files)| files)
    }
}

/// The number in the path of a picked file, such as `/picked/3/a.txt`.
pub fn picked_number(path: &[u8]) -> Option<u64> {
    let rest = path.strip_prefix(b"/picked/")?;
    let number = rest.split(|byte| *byte == b'/').next()?;
    str::from_utf8(number).ok()?.parse().ok()
}

/// Checks that a grant is of the file at this path from the user's own directory, and makes the
/// two that the other program can get. Otherwise a program could have another one find a file of
/// its choice at any place, such as where that has its settings.
pub fn check(
    home: &mut Home,
    grant: Endpoint,
    path: &str,
) -> Result<(Endpoint, Endpoint), Failure> {
    let is_plain = |part: &str| !matches!(part, "" | "." | "..");
    // Never the whole directory: nobody means that when they drag its icon.
    if !path.split('/').all(is_plain) {
        return Err(Failure::BadArgument);
    }
    home.check_and_share(grant, path)
}
