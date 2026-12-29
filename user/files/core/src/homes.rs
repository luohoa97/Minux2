//! Brings the homes of users along from where older versions of Minux had them, which was
//! `/var/users`.
//!
//! Usually that is one step on the disk: the directory gets its new name. An older version
//! that someone starts from the boot menu knows nothing about that, and makes new homes in
//! the old place. What was saved there goes into the home that the user already has, in
//! a directory of its own. Nothing gets replaced or mixed up.
//!
//! The computer can stop between any two steps. The next start then does the rest.

use crate::mount::LeftOut;
use core::fmt::Write;
use ext2::{Disk, Ext2, Problem, ROOT, Type};
use files_protocol::{HOMES, MAX_NAME};

/// Where the homes were, in `/var`.
const OLD: &[u8] = b"users";
/// What a home from there is called in the one that the user already has. The ones after
/// the first also get a number.
const KEPT: &str = "old-home";

/// Moves everything to the new place. What can't move stays, and `report` gets its name.
pub(crate) fn move_homes<D: Disk>(
    disk: &mut Ext2<D>,
    report: &mut impl FnMut(&[u8], LeftOut),
) -> Result<(), Problem> {
    let Some(old) = find_directory(disk, ROOT, OLD)? else {
        return Ok(());
    };
    let new = HOMES.strip_prefix("/var/").expect("homes are on the disk");
    let new = new.as_bytes();
    let there = disk.find(ROOT, new)?;
    let homes = match there {
        Some(homes) if homes != old && !is_empty(disk, homes)? => homes,
        _ => match rename(disk, (ROOT, OLD), (ROOT, new)) {
            Err(Problem::Full) => {
                report(OLD, LeftOut::Full);
                return Ok(());
            }
            result => return result,
        },
    };
    if disk.inode(homes)?.kind() != Type::Directory {
        report(new, LeftOut::InTheWay);
        return Ok(());
    }

    // Each one that moves is gone from the list, so only those that stay count.
    let mut stay = 0;
    let mut name = [0; MAX_NAME];
    while let Some(length) = entry(disk, old, stay, &mut name)? {
        let name = &name[..length];
        let why = match move_home(disk, (old, homes), name) {
            Ok(true) => continue,
            Ok(false) => LeftOut::InTheWay,
            Err(Problem::Full) => LeftOut::Full,
            Err(problem) => return Err(problem),
        };
        report(name, why);
        stay += 1;
    }
    match stay {
        0 => remove(disk, ROOT, OLD),
        _ => Ok(()),
    }
}

/// Returns whether there was a place for it.
fn move_home<D: Disk>(
    disk: &mut Ext2<D>,
    (old, homes): (u32, u32),
    name: &[u8],
) -> Result<bool, Problem> {
    let this = disk.find(old, name)?.ok_or(Problem::Damaged)?;
    let Some(home) = disk.find(homes, name)? else {
        rename(disk, (old, name), (homes, name))?;
        return Ok(true);
    };
    let is_directory = |disk: &mut Ext2<D>, i| {
        let kind = disk.inode(i)?.kind();
        Ok::<_, Problem>(kind == Type::Directory)
    };
    if !is_directory(disk, this)? || !is_directory(disk, home)? {
        return Ok(false);
    }
    if this == home || is_empty(disk, home)? {
        rename(disk, (old, name), (homes, name))?;
    } else if is_empty(disk, this)? {
        remove(disk, old, name)?;
    } else {
        let mut kept = Kept::new(1);
        // It already has the new name if the computer stopped in the middle of this.
        while disk.find(home, kept.name())?.is_some_and(|i| i != this) {
            kept = Kept::new(kept.number + 1);
        }
        rename(disk, (old, name), (home, kept.name()))?;
    }
    Ok(true)
}

/// A name for a home that goes into another one.
struct Kept {
    number: u32,
    text: [u8; 24],
    length: usize,
}

impl Kept {
    fn new(number: u32) -> Self {
        let mut new = Self {
            number,
            text: [0; 24],
            length: 0,
        };
        let written = match number {
            1 => new.write_str(KEPT),
            _ => write!(new, "{KEPT}-{number}"),
        };
        written.expect("there is room for any number");
        new
    }

    fn name(&self) -> &[u8] {
        &self.text[..self.length]
    }
}

impl Write for Kept {
    fn write_str(&mut self, text: &str) -> core::fmt::Result {
        let end = self.length + text.len();
        let place = self.text.get_mut(self.length..end);
        place
            .ok_or(core::fmt::Error)?
            .copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}

fn find_directory<D: Disk>(
    disk: &mut Ext2<D>,
    parent: u32,
    name: &[u8],
) -> Result<Option<u32>, Problem> {
    let Some(found) = disk.find(parent, name)? else {
        return Ok(None);
    };
    let is_directory = disk.inode(found)?.kind() == Type::Directory;
    Ok(is_directory.then_some(found))
}

/// The name of an entry of a directory, counted from 0. Returns how long it is.
fn entry<D: Disk>(
    disk: &mut Ext2<D>,
    directory: u32,
    number: usize,
    name: &mut [u8; MAX_NAME],
) -> Result<Option<usize>, Problem> {
    let mut place = 0;
    for _ in 0..number {
        disk.next_entry(directory, &mut place, name)?;
    }
    let found = disk.next_entry(directory, &mut place, name)?;
    Ok(found.map(|(_, length)| length))
}

/// Whether something is a directory with nothing in it.
fn is_empty<D: Disk>(disk: &mut Ext2<D>, i: u32) -> Result<bool, Problem> {
    Ok(disk.inode(i)?.kind() == Type::Directory
        && disk.next_entry(i, &mut 0, &mut [0; MAX_NAME])?.is_none())
}

fn rename<D: Disk>(
    disk: &mut Ext2<D>,
    from: (u32, &[u8]),
    to: (u32, &[u8]),
) -> Result<(), Problem> {
    match disk.rename(from, to, 0)? {
        Some(replaced) => disk.free(replaced, 0),
        None => Ok(()),
    }
}

/// Only for an empty directory.
fn remove<D: Disk>(disk: &mut Ext2<D>, parent: u32, name: &[u8]) -> Result<(), Problem> {
    let removed = disk.remove(parent, name, 0)?;
    disk.free(removed, 0)
}
