//! What is in a `.hatpak` and in a repository, and where installed programs are. The command
//! `hatpak`, the C library that starts them, and the build all use this.
//!
//! A `.hatpak` is one program with everything it needs. It's a tar archive with two files:
//! `signature`, and `contents.tar.gz`, which looks like a small `/usr`:
//!
//! ```text
//! about                                what it is, see [`About`]
//! bin/cube                             the program, called like in `about`
//! share/needs/cube.needs               what it needs, as for any program
//! share/applications/cube.desktop      its entry in the menu
//! share/icons/cube.png                 the icon for that
//! share/cube/                          whatever else it wants to read
//! ```
//!
//! The program finds all of that in `/app`, only to read.
//!
//! A repository is a directory on any web server, with `.hatpak` files and a [`List`] of them
//! called [`LIST`]. The list and each file are signed with the same key, see [`Signed`].

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

extern crate alloc;

mod about;
mod archive;
mod desktop;
pub mod everyone;
mod installed;
mod list;
#[cfg(test)]
mod tests;

pub use about::{About, MAX_NAME, is_name, is_text, repository_url};
pub use archive::{BLOCK, CONTENTS, SIGNATURE, clean_path, header};
pub use desktop::{entry, types};
pub use installed::{Installed, NEEDS, Remote, defaults, first, name_for};
pub use list::{Item, List};

/// Where all of this is in the user's own directory. Init can hand that over to a menu, and
/// its paths have to be short.
pub const DIRECTORY: &str = ".local/hatpak";
/// The same for programs that everyone has. Only the service [`everyone`] writes there.
pub const FOR_EVERYONE: &str = "/var/lib/hatpak";
/// In there, with an [`Installed`] for each program. The shell finds programs by these names.
pub const PROGRAMS: &str = "bin";
/// In there, with the contents of each version. See [`Installed::files`].
pub const VERSIONS: &str = "programs";
/// In there, with a [`Remote`] for each repository.
pub const REMOTES: &str = "remotes";
/// In there, with an empty file for each repository that came with the system and that the user
/// removed.
pub const REMOVED: &str = "removed";
/// In there, with the last [`List`] of each repository, without its signature.
pub const LISTS: &str = "lists";
/// In there, with `applications` and `icons` for menus, like `/usr/share`.
pub const SHARE: &str = "share";
/// In there, for what isn't complete yet.
pub const UNFINISHED: &str = "new";

/// The repositories that everyone has from the start, for [`defaults`].
pub const DEFAULTS: &str = "/etc/hatpak/remotes";

/// The programs that come by themselves when someone logs in, for [`first`].
pub const FIRST: &str = "/etc/hatpak/first";
/// In [`FOR_EVERYONE`], with an empty file for each of those that was there once. So one that
/// somebody removed stays away.
pub const HAD: &str = "had";

/// Where a program finds what was in its file.
pub const APP: &str = "/app";

/// The name of the list in a repository.
pub const LIST: &str = "programs";

/// A text with the key that signed it before it. Whoever knows that key already compares it.
/// Someone who sees it for the first time only learns that later ones are by the same people.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signed<'a> {
    pub key: [u8; 32],
    /// For `signed::Statement`.
    pub statement: &'a str,
    /// What comes after that.
    pub rest: &'a str,
}

impl<'a> Signed<'a> {
    pub fn parse(text: &'a str) -> Option<Self> {
        let (key, text) = text.split_once('\n')?;
        let end = text.find("\nsignature ")? + 1;
        let end = end + text[end..].find('\n')? + 1;
        let (statement, rest) = text.split_at(end);
        Some(Self {
            key: from_hex(key.strip_prefix("key ")?)?,
            statement,
            rest,
        })
    }

    pub fn text(&self) -> alloc::string::String {
        let Self {
            key,
            statement,
            rest,
        } = self;
        alloc::format!("key {}\n{statement}{rest}", to_hex(key))
    }
}

pub fn to_hex(bytes: &[u8]) -> alloc::string::String {
    bytes.iter().map(|b| alloc::format!("{b:02x}")).collect()
}

pub fn from_hex(text: &str) -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    // Only one way to write each, so that texts can be compared.
    let is_digit = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
    if text.len() != 64 || !text.bytes().all(is_digit) {
        return None;
    }
    for (byte, digits) in bytes.iter_mut().zip(text.as_bytes().chunks(2)) {
        *byte = u8::from_str_radix(str::from_utf8(digits).ok()?, 16).ok()?;
    }
    Some(bytes)
}

/// The value of the next line, which must start with this word.
fn value<'a>(lines: &mut core::str::Lines<'a>, word: &str) -> Option<&'a str> {
    lines.next()?.strip_prefix(word)?.strip_prefix(' ')
}
