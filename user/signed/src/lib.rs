//! Decides which versions of a system a computer takes, and checks who made a program.
//!
//! Whoever makes a distro signs each version with a private key, and computers that have
//! the distro know the public one. A signature is a short text: a statement about the
//! version, and as its last line the Ed25519 signature of everything before that.
//!
//! ```text
//! minux version
//! title Example Distro 1 from 2026-12-29 18:00:00
//! number 1798528664
//! hash 5b41…
//! signature 09af…
//! ```
//!
//! The first line says what it's [`About`], so that nobody can use a signature for something
//! else than what it was made for.
//!
//! This can't stop someone who can write to the disk directly. They could also change
//! which key it trusts, or the bootloader.

#![cfg_attr(not(test), no_std)]

use core::fmt;
use ed25519_compact::{PublicKey, Signature};

/// What someone signed. The same key can be for all of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// A version of a system.
    Version,
    /// A `.hatpak`, which has one program.
    Program,
    /// The list of the programs in a repository.
    Repository,
    /// A finished build of a part of Minux that takes long.
    Build,
}

impl About {
    /// No other kind starts like this.
    fn start(self) -> &'static str {
        match self {
            Self::Version => "minux version\n",
            Self::Program => "minux program\n",
            Self::Repository => "minux repository\n",
            Self::Build => "minux build\n",
        }
    }
}

const LAST: &str = "signature ";

/// A public key.
pub type Key = [u8; 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Statement<'a> {
    /// What the boot menu shows.
    pub title: &'a str,
    /// Newer versions have higher ones.
    pub number: u64,
    /// The SHA-256 hash that stands for everything in the version.
    pub hash: [u8; 32],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The text isn't a signature at all.
    Nonsense,
    /// Another key signed it, or someone changed the statement.
    Untrusted,
    /// The signature is good, but for something else.
    Different,
    /// A newer one was here already.
    Older,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::Nonsense => "its signature makes no sense",
            Self::Untrusted => "it isn't signed with the key that is trusted here",
            Self::Different => "its signature is for something else",
            Self::Older => "it's older than what was here already",
        })
    }
}

impl core::error::Error for Refusal {}

impl<'a> Statement<'a> {
    /// Reads a signature without checking it.
    pub fn read(text: &'a str) -> Option<Self> {
        Some(split(About::Version, text)?.1)
    }

    /// Checks only that this key signed it.
    pub fn signed_by(key: &Key, about: About, text: &'a str) -> Result<Self, Refusal> {
        let (signed, statement, signature) = split(about, text).ok_or(Refusal::Nonsense)?;
        PublicKey::new(*key)
            .verify(signed, &Signature::new(signature))
            .map_err(|_| Refusal::Untrusted)?;
        Ok(statement)
    }

    /// Whether a computer takes the version with this title and hash as an update. It
    /// trusts `key`, and `newest` is the highest number that it ever took.
    pub fn check(
        text: &'a str,
        key: &Key,
        newest: u64,
        title: &str,
        hash: &[u8; 32],
    ) -> Result<Self, Refusal> {
        let statement = Self::signed_by(key, About::Version, text)?;
        if statement.title != title || statement.hash != *hash {
            return Err(Refusal::Different);
        }
        if statement.number < newest {
            return Err(Refusal::Older);
        }
        Ok(statement)
    }
}

/// The part that is signed, what it says, and the signature.
fn split(about: About, text: &str) -> Option<(&str, Statement<'_>, [u8; 64])> {
    let at = text.rfind(LAST)?;
    let (signed, last) = text.split_at(at);
    let signature = from_hex(last.strip_prefix(LAST)?.strip_suffix('\n')?)?;
    let mut lines = signed
        .strip_prefix(about.start())?
        .strip_suffix('\n')?
        .split('\n');
    let statement = Statement {
        title: lines.next()?.strip_prefix("title ")?,
        number: lines.next()?.strip_prefix("number ")?.parse().ok()?,
        hash: from_hex(lines.next()?.strip_prefix("hash ")?)?,
    };
    lines
        .next()
        .is_none()
        .then_some((signed, statement, signature))
}

pub fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let mut bytes = [0; N];
    if text.len() != 2 * N || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..][..2], 16).ok()?;
    }
    Some(bytes)
}

#[cfg(any(test, feature = "sign"))]
mod sign {
    extern crate alloc;

    use super::{About, Key, LAST, Statement};
    use alloc::{format, string::String};
    use ed25519_compact::{KeyPair, Seed};

    pub fn to_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    pub fn public_key(private: &[u8; 32]) -> Key {
        *KeyPair::from_seed(Seed::new(*private)).pk
    }

    impl Statement<'_> {
        /// Signs a version. Nothing if the title has more than one line.
        pub fn sign(&self, private: &[u8; 32]) -> Option<String> {
            self.sign_as(About::Version, private)
        }

        /// The same for anything.
        pub fn sign_as(&self, about: About, private: &[u8; 32]) -> Option<String> {
            let Self {
                title,
                number,
                hash,
            } = self;
            if title.contains('\n') {
                return None;
            }
            let hash = to_hex(hash);
            let start = about.start();
            let mut text = format!("{start}title {title}\nnumber {number}\nhash {hash}\n");
            let keys = KeyPair::from_seed(Seed::new(*private));
            let signature = keys.sk.sign(&text, None);
            text += &format!("{LAST}{}\n", to_hex(&*signature));
            Some(text)
        }
    }
}
#[cfg(any(test, feature = "sign"))]
pub use sign::{public_key, to_hex};

#[cfg(test)]
mod tests {
    use super::*;

    // Only for these tests.
    const PRIVATE: [u8; 32] = [1; 32];
    const HASH: [u8; 32] = [7; 32];

    fn signed(title: &str, number: u64) -> String {
        let statement = Statement {
            title,
            number,
            hash: HASH,
        };
        statement.sign(&PRIVATE).unwrap()
    }

    fn check(text: &str, newest: u64) -> Result<u64, Refusal> {
        let key = public_key(&PRIVATE);
        Statement::check(text, &key, newest, "A 1", &HASH).map(|statement| statement.number)
    }

    #[test]
    fn takes_only_what_is_new_and_signed() {
        let text = signed("A 1", 5);
        assert_eq!(check(&text, 0), Ok(5));
        assert_eq!(check(&text, 5), Ok(5));
        assert_eq!(check(&text, 6), Err(Refusal::Older));
        let other = public_key(&[2; 32]);
        let by_other = Statement::check(&text, &other, 0, "A 1", &HASH);
        assert_eq!(by_other, Err(Refusal::Untrusted));
        let key = public_key(&PRIVATE);
        let for_other = Statement::check(&text, &key, 0, "A 1", &[8; 32]);
        assert_eq!(for_other, Err(Refusal::Different));
        assert_eq!(check(&signed("B", 5), 0), Err(Refusal::Different));
    }

    #[test]
    fn notices_every_change() {
        let text = signed("A 1", 5);
        for i in 0..text.len() {
            let mut changed = text.clone().into_bytes();
            changed[i] ^= 1;
            let changed = String::from_utf8(changed).unwrap();
            assert!(check(&changed, 0).is_err(), "{changed}");
            assert!(check(&text[..i], 0).is_err());
        }
        assert!(check(&(text.clone() + "\n"), 0).is_err());
        assert!(check(&text.replace("number 5\n", "number 5\nnumber 9\n"), 0).is_err());
    }

    #[test]
    fn keeps_kinds_apart() {
        let key = public_key(&PRIVATE);
        let statement = Statement {
            title: "A 1",
            number: 5,
            hash: HASH,
        };
        let all = [
            About::Version,
            About::Program,
            About::Repository,
            About::Build,
        ];
        for signed in all {
            let text = statement.sign_as(signed, &PRIVATE).unwrap();
            for about in all {
                let found = Statement::signed_by(&key, about, &text);
                assert_eq!(found.is_ok(), signed == about);
            }
        }
    }

    #[test]
    fn has_one_line_for_the_title() {
        let statement = Statement {
            title: "A\nnumber 9",
            number: 1,
            hash: HASH,
        };
        assert_eq!(statement.sign(&PRIVATE), None);
        // A title can look like the last line.
        let text = signed("signature 00", 5);
        assert_eq!(Statement::read(&text).unwrap().title, "signature 00");
    }
}
