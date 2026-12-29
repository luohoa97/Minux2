//! Reads the names of the files that are there from the start. Most come in a `tar`
//! archive, so any computer can make one. Those of `/usr` can be in a list instead.

use crate::{
    content::Memory,
    tree::{Contents, TOP, Tree},
};
use ext2::Disk;
use files_protocol::{Failure, MAX_NAME};
use store::list::{Entry, entries};

const BLOCK: usize = 512;

/// Why something in the archive was left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// Not in `/usr`, `/etc` or `/var`.
    WrongPlace,
    /// Links and devices, for example, or a name in a format that isn't supported.
    /// GNU tar's `--format=ustar` avoids those.
    Unsupported,
    /// Two files have the same name, or one is also a directory.
    Twice,
    TooMany,
    /// The archive or the list is damaged from here on.
    Damaged,
}

/// Adds everything in the tree's image. Tells `report` what doesn't work, with the
/// name, and goes on with the rest.
pub fn load<M: Memory, D: Disk>(tree: &mut Tree<M, D>, mut report: impl FnMut(&[u8], Problem)) {
    let image = tree.image();
    let mut at = 0;
    // Whether the last entry only describes this one, in a way that this doesn't
    // understand. Its name could be wrong then.
    let mut skip = false;
    while let Some(header) = image.get(at..at + BLOCK) {
        if header.iter().all(|b| *b == 0) {
            return;
        }
        let Some(size) = read_size(header) else {
            return report(b"", Problem::Damaged);
        };
        let start = at + BLOCK;
        let is_inside = start
            .checked_add(size)
            .is_some_and(|end| end <= image.len());
        if !is_inside {
            return report(b"", Problem::Damaged);
        }
        at = start + size.next_multiple_of(BLOCK);

        let mut buffer = [0; 256];
        let path = read_path(header, &mut buffer);
        let kind = header[156];
        let result = match kind {
            // Says something about the whole archive, such as who made it.
            b'g' => continue,
            b'x' | b'L' | b'K' => {
                skip = true;
                continue;
            }
            _ if core::mem::take(&mut skip) => Err(Problem::Unsupported),
            0 | b'0' => add(tree, path, Some(Contents::Image { start, size })),
            b'5' => add(tree, path, None),
            _ => Err(Problem::Unsupported),
        };
        if let Err(problem) = result {
            report(path, problem);
        }
    }
    if at != image.len() {
        report(b"", Problem::Damaged);
    }
}

/// Adds everything in a list to `/usr`, like [`load`].
pub fn load_list<M: Memory, D: Disk>(
    tree: &mut Tree<M, D>,
    list: &[u8],
    mut report: impl FnMut(&[u8], Problem),
) {
    let usr = tree.child(TOP, b"usr").expect("every tree has it");
    for entry in entries(list) {
        let (path, contents) = match entry {
            Ok(Entry::Directory { path }) => (path, None),
            Ok(Entry::File {
                path,
                size,
                hash_at,
            }) => (path, Some(Contents::Store { hash_at, size })),
            Err(_) => return report(b"", Problem::Damaged),
        };
        if let Err(problem) = add_below(tree, usr, path, contents) {
            report(path, problem);
        }
    }
}

/// Reads an octal number.
fn read_number(field: &[u8]) -> Option<u64> {
    let end = field.iter().position(|b| matches!(b, 0 | b' '));
    let digits = &field[..end.unwrap_or(field.len())];
    digits.iter().try_fold(0u64, |number, digit| match digit {
        b'0'..=b'7' => number.checked_mul(8)?.checked_add(u64::from(digit - b'0')),
        _ => None,
    })
}

/// The size of a file, if its header makes sense.
fn read_size(header: &[u8]) -> Option<usize> {
    let sum = header.iter().enumerate().map(|(i, byte)| match i {
        // The sum itself counts as spaces.
        148..156 => u64::from(b' '),
        _ => u64::from(*byte),
    });
    let expected = header[148..156].trim_ascii_start();
    if read_number(expected)? != sum.sum::<u64>() {
        return None;
    }
    read_number(header[124..136].trim_ascii_start())?
        .try_into()
        .ok()
}

/// A long path is in two parts.
fn read_path<'b>(header: &[u8], buffer: &'b mut [u8; 256]) -> &'b [u8] {
    let text = |field: &'static core::ops::Range<usize>| {
        let field = &header[field.clone()];
        let end = field.iter().position(|b| *b == 0);
        &field[..end.unwrap_or(field.len())]
    };
    let mut length = 0;
    // GNU tar's own format has something else there.
    if header[257..263] == *b"ustar\0" {
        let prefix = text(&(345..500));
        if !prefix.is_empty() {
            buffer[..prefix.len()].copy_from_slice(prefix);
            buffer[prefix.len()] = b'/';
            length = prefix.len() + 1;
        }
    }
    let name = text(&(0..100));
    buffer[length..length + name.len()].copy_from_slice(name);
    &buffer[..length + name.len()]
}

/// Adds a file, or a directory if there is no place for its contents. Also adds the
/// directories it's in.
fn add<M: Memory, D: Disk>(
    tree: &mut Tree<M, D>,
    path: &[u8],
    contents: Option<Contents>,
) -> Result<(), Problem> {
    add_below(tree, TOP, path, contents)
}

fn add_below<M: Memory, D: Disk>(
    tree: &mut Tree<M, D>,
    top: u32,
    path: &[u8],
    contents: Option<Contents>,
) -> Result<(), Problem> {
    let mut names = path
        .split(|b| *b == b'/')
        .filter(|name| !name.is_empty() && *name != b".")
        .peekable();
    let mut here = top;
    while let Some(name) = names.next() {
        if name == b".." || name.len() > MAX_NAME {
            return Err(Problem::Unsupported);
        }
        let found = tree.child(here, name);
        if here == TOP && found.is_none() {
            return Err(Problem::WrongPlace);
        }
        let too_many = |_: Failure| Problem::TooMany;
        here = match (found, contents) {
            (None, Some(contents)) if names.peek().is_none() => {
                return tree.add_file(here, name, contents).map_err(too_many);
            }
            (None, _) => tree.add_directory(here, name).map_err(too_many)?,
            (Some(found), _) if tree.node(found).is_directory() => found,
            (Some(_), _) => return Err(Problem::Twice),
        };
    }
    match contents {
        None => Ok(()),
        // There is a directory with this name.
        Some(_) => Err(Problem::Twice),
    }
}
