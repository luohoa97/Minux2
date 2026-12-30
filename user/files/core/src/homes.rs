//! Brings the homes of users along from where older versions of Minux had them, which was
//! `/var/users`.
//!
//! Usually that is one step on the disk: the directory gets its new name. An older version
//! that someone starts from the boot menu knows nothing about that, and makes new homes in
//! the old place. What was saved there goes into the home that the user already has, in
//! a directory of its own. Nothing gets replaced or mixed up.
//!
//! In the same way, what programs saved moves inside of each home, from `~/Programs` to a hidden
//! place, see [`downloads`]. If a program has something in both, because someone started an older
//! version in between, it goes on with what is in the new place. The other one is kept beside it.
//!
//! The computer can stop between any two steps. The next start then does the rest.

use crate::mount::LeftOut;
use core::fmt::Write;
use ext2::{Disk, Ext2, Problem, ROOT, Type};
use files_protocol::{HOMES, MAX_NAME, downloads};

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

/// Moves what programs saved in any home on this disk.
pub(crate) fn move_all_programs<D: Disk>(
    disk: &mut Ext2<D>,
    report: &mut impl FnMut(&[u8], LeftOut),
) -> Result<(), Problem> {
    let homes = HOMES.strip_prefix("/var/").expect("homes are on the disk");
    let Some(homes) = find_directory(disk, ROOT, homes.as_bytes())? else {
        return Ok(());
    };
    let (mut place, mut name) = (0, [0; MAX_NAME]);
    while let Some((home, _)) = disk.next_entry(homes, &mut place, &mut name)? {
        if disk.inode(home)?.kind() == Type::Directory {
            move_programs(disk, home, report);
        }
    }
    Ok(())
}

/// The same for one home. If something goes wrong, the rest stays where it is, and nothing else
/// has to suffer from that.
pub(crate) fn move_programs<D: Disk>(
    disk: &mut Ext2<D>,
    home: u32,
    report: &mut impl FnMut(&[u8], LeftOut),
) {
    let why = match move_programs_in(disk, home) {
        Ok(true) => return,
        Ok(false) => LeftOut::InTheWay,
        Err(Problem::Full) => LeftOut::Full,
        Err(_) => LeftOut::Damaged,
    };
    report(downloads::OLD, why);
}

/// Returns whether there was a place for them.
fn move_programs_in<D: Disk>(disk: &mut Ext2<D>, home: u32) -> Result<bool, Problem> {
    let Some(old) = find_directory(disk, home, downloads::OLD)? else {
        return Ok(true);
    };
    let mut new = None;
    let (mut place, mut name) = (0, [0; MAX_NAME]);
    // Those that move don't change the places of the others.
    while let Some((this, length)) = disk.next_entry(old, &mut place, &mut name)? {
        let name = &name[..length];
        // Anything else is the user's own, who can have a directory with that name.
        let Some(ending) = downloads::ending(name) else {
            continue;
        };
        if disk.inode(this)?.kind() != Type::Directory {
            continue;
        }
        let new = match new {
            Some(new) => new,
            None => {
                let mut at = home;
                for part in downloads::PLACE {
                    at = match disk.find(at, part.as_bytes())? {
                        Some(there) if disk.inode(there)?.kind() == Type::Directory => there,
                        Some(_) => return Ok(false),
                        None => disk.create(at, part.as_bytes(), true, 0)?,
                    };
                }
                *new.insert(at)
            }
        };
        move_program(disk, (old, new), (this, name), ending)?;
    }
    if is_empty(disk, old)? {
        remove(disk, home, downloads::OLD)?;
    }
    Ok(true)
}

fn move_program<D: Disk>(
    disk: &mut Ext2<D>,
    (old, new): (u32, u32),
    (this, name): (u32, &[u8]),
    ending: &[u8],
) -> Result<(), Problem> {
    // People can have renamed the program, so only the ending counts.
    let (mut place, mut other) = (0, [0; MAX_NAME]);
    let there = loop {
        match disk.next_entry(new, &mut place, &mut other)? {
            None => break None,
            Some((i, length)) if downloads::ending(&other[..length]) == Some(ending) => {
                break Some((i, length));
            }
            Some(_) => {}
        }
    };
    match there {
        // It already has the new name if the computer stopped in the middle of this.
        Some((there, _)) if there == this => {}
        Some((there, length)) if is_empty(disk, there)? => {
            remove(disk, new, &other[..length])?;
        }
        Some(_) if is_empty(disk, this)? => return remove(disk, old, name),
        Some(_) => {
            let mut kept = Kept::new(name, downloads::KEPT, 1);
            while disk.find(new, kept.name())?.is_some_and(|i| i != this) {
                kept = Kept::new(name, downloads::KEPT, kept.number + 1);
            }
            return rename(disk, (old, name), (new, kept.name()));
        }
        None => {}
    }
    rename(disk, (old, name), (new, name))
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
        let mut kept = Kept::new(b"", KEPT, 1);
        // It already has the new name if the computer stopped in the middle of this.
        while disk.find(home, kept.name())?.is_some_and(|i| i != this) {
            kept = Kept::new(b"", KEPT, kept.number + 1);
        }
        rename(disk, (old, name), (home, kept.name()))?;
    }
    Ok(true)
}

/// A name for something whose own name is taken.
struct Kept {
    number: u32,
    text: [u8; MAX_NAME],
    length: usize,
}

impl Kept {
    /// `before` can't be close to the longest name.
    fn new(before: &[u8], word: &str, number: u32) -> Self {
        let mut new = Self {
            number,
            text: [0; MAX_NAME],
            length: before.len(),
        };
        new.text[..before.len()].copy_from_slice(before);
        let written = match number {
            1 => new.write_str(word),
            _ => write!(new, "{word}-{number}"),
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
