//! Versions of the system on the disk that Minux starts from. `cargo xtask` makes that disk,
//! and `system update` changes it from inside. Both take what they have to agree on from here.
//!
//! The disk has two partitions. The bootloader reads the first, which has the boot menu, a
//! file that says whom the disk trusts, and a directory with the kernel and so on for each
//! version. The second is the store, with the files of `/usr` for all of them.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(test)]
extern crate std;

pub mod fat;
pub mod machine;
pub mod menu;
pub mod protocol;
pub mod recipe;
#[cfg(test)]
mod tests;

/// How many versions to keep. The one from before the last change may be the last that
/// worked, but it can also take two tries to notice that.
pub const KEPT: usize = 3;

/// Files at the top of the first partition: the menu, and which key the disk trusts with the
/// number of the newest version that it ever had. Disks without that one take everything from
/// `cargo xtask`, and nothing from inside until the user trusts a key.
pub const MENU: &str = "limine.conf";
pub const TRUST: &str = "trust";
/// Has a directory for each version, called like its ID.
pub const VERSIONS: &str = "versions";

/// The list of what is in `/usr`, and an archive with the first `/etc` and `/var`.
pub const LIST: &str = "usr.list";
pub const FILES: &str = "files.tar";
/// Beside a version's other files: its signature, the key for the next one, and where to look
/// for that.
pub const SIGNATURE: &str = "signature";
pub const KEY: &str = "key";
pub const IMAGE: &str = "image";
/// Where a version really came from, if that was from inside. It isn't signed.
pub const ORIGIN: &str = "origin";
/// Has the version's ID, so that a running system knows which one it is.
pub const RUNNING: &str = "version";

/// The first files of each version, in this order.
pub const FIRST: [&str; 3] = ["kernel", "init", "tests"];

/// What Minux can start, and the options for the kernel that do it.
pub const MODES: [(&str, &str); 5] = [
    ("weston", ""),
    ("labwc", "argument=43"),
    ("easton", "argument=40"),
    ("console", "argument=9"),
    ("headless", "argument=21"),
];

/// Whether the bootloader hands a file to Minux. The others are only for updates, and
/// everything is a part of the hash in any case.
pub fn is_module(name: &str) -> bool {
    !matches!(name, KEY | IMAGE)
}

/// Whom a disk trusts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trust {
    pub key: signed::Key,
    pub newest: u64,
}

impl Trust {
    pub fn parse(text: &str) -> Option<Self> {
        let (key, newest) = text.trim_end().split_once('\n')?;
        Some(Self {
            key: signed::from_hex(key.strip_prefix("key ")?)?,
            newest: newest.strip_prefix("newest ")?.parse().ok()?,
        })
    }
}

impl core::fmt::Display for Trust {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "key {}\nnewest {}\n", Hex(&self.key), self.newest)
    }
}

/// Shows bytes as digits.
pub struct Hex<'a>(pub &'a [u8]);

impl core::fmt::Display for Hex<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}
