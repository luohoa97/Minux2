//! The list of what is in a version of `/usr`. It's text, with a line for each file and
//! directory:
//!
//! ```text
//! minux files 1
//! directory lib
//! file 3d248ca5… 91 lib/os-release
//! ```
//!
//! Directories come before what is in them.

use crate::{File, Hash};

/// The first line. The number changes when older systems can't read the rest.
pub const START: &str = "minux files 1\n";

pub enum Entry<'a> {
    Directory {
        path: &'a [u8],
    },
    /// Also says where in the list the hash is, see [`read_hash`].
    File {
        path: &'a [u8],
        size: u64,
        hash_at: usize,
    },
}

/// Something in the list makes no sense.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Damaged;

/// Goes through a list. Ends after the first mistake.
pub fn entries(list: &[u8]) -> impl Iterator<Item = Result<Entry<'_>, Damaged>> {
    let has_start = list.starts_with(START.as_bytes());
    let mut at = Some(if has_start { START.len() } else { 0 });
    core::iter::from_fn(move || {
        let start = at.take()?;
        if !has_start {
            return Some(Err(Damaged));
        }
        let rest = &list[start..];
        if rest.is_empty() {
            return None;
        }
        // Without this, a list that was cut off could look complete.
        let Some(length) = rest.iter().position(|b| *b == b'\n') else {
            return Some(Err(Damaged));
        };
        let entry = read_line(&rest[..length], start);
        if entry.is_some() {
            at = Some(start + length + 1);
        }
        Some(entry.ok_or(Damaged))
    })
}

/// The file in a line of a list, without its end, or nothing if it's a directory. For lists
/// that aren't in memory as a whole. The first line of a list isn't for this.
pub fn file_in(line: &[u8]) -> Result<Option<File>, Damaged> {
    match read_line(line, 0).ok_or(Damaged)? {
        Entry::Directory { .. } => Ok(None),
        Entry::File { size, hash_at, .. } => {
            Ok(Some(read_hash(line, hash_at, size).ok_or(Damaged)?))
        }
    }
}

fn read_line(line: &[u8], start: usize) -> Option<Entry<'_>> {
    let mut parts = line.splitn(2, |b| *b == b' ');
    let (kind, rest) = (parts.next()?, parts.next()?);
    match kind {
        b"directory" => Some(Entry::Directory { path: rest }),
        b"file" => {
            let mut parts = rest.splitn(3, |b| *b == b' ');
            let (hash, size, path) = (parts.next()?, parts.next()?, parts.next()?);
            parse_hash(hash)?;
            Some(Entry::File {
                path,
                size: str::from_utf8(size).ok()?.parse().ok()?,
                hash_at: start + b"file ".len(),
            })
        }
        _ => None,
    }
}

pub(crate) fn parse_hash(digits: &[u8]) -> Option<Hash> {
    let digits: &[u8; 64] = digits.try_into().ok()?;
    let mut hash = [0; 32];
    for (i, digit) in digits.iter().enumerate() {
        let digit = match digit {
            b'0'..=b'9' => digit - b'0',
            b'a'..=b'f' => digit - b'a' + 10,
            _ => return None,
        };
        hash[i / 2] |= digit << (4 * (1 - i % 2));
    }
    Some(hash)
}

/// The file at a place that an [`Entry::File`] from the same list has.
pub fn read_hash(list: &[u8], hash_at: usize, size: u64) -> Option<File> {
    let hash = parse_hash(list.get(hash_at..hash_at + 64)?)?;
    Some(File { hash, size })
}
