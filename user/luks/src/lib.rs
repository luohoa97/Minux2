//! Encrypted containers in the format LUKS2, which Linux's `cryptsetup` can open.
//!
//! A container has a random key for its contents. That key is in the header, encrypted once for
//! each way to unlock it, which the format calls a key slot. So a password can change without
//! touching the contents, another way to unlock can be added later, and without all key slots
//! nobody can ever read the contents again.
//!
//! Nothing here is an invention of ours. The format is described in cryptsetup's
//! `docs/on-disk-format-luks2.pdf`, and the ciphers and hashes are from the RustCrypto project:
//!
//! - AES-256-XTS for the contents, in sectors of 4 KiB, as cryptsetup calls `aes-xts-plain64`.
//! - Argon2id to turn a password into a key, slowly and with much memory. That is what makes
//!   guessing expensive.
//!
//! What this can't do: XTS hides contents, but doesn't notice changes. Someone who can write to
//! the disk can put back an older version of a block, or turn one into garbage. And someone who
//! copied the header while an old password was good can still unlock that copy with it.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;
#[cfg(test)]
extern crate std;

mod header;
mod sectors;
mod slot;
#[cfg(test)]
mod tests;

pub use sectors::{BLOCK, Contents, KEY};
pub use slot::Cost;
use zeroize::Zeroizing;

use alloc::vec::Vec;
use header::{HEADER, Header};

/// Where the contents start in containers that this makes.
pub const CONTENTS: u64 = 2 << 20;

/// The key for the contents. It's wiped when nobody needs it any more.
pub type Key = Zeroizing<[u8; KEY]>;

/// Where a container is kept.
pub trait Storage {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure>;
    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure>;
    /// Makes sure that everything written so far stays, even without power.
    fn flush(&mut self) -> Result<(), Failure>;
}

/// Why the storage didn't do something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Full,
    Broken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// No key slot opens with this password.
    WrongPassword,
    /// It's no container, or neither of the two headers is whole.
    Damaged,
    /// It uses something that this doesn't know.
    Unsupported,
    /// There isn't as much memory as the password needs.
    NoMemory,
    /// All key slots are taken.
    NoSlot,
    /// The storage has no more room.
    Full,
    /// There are no random numbers.
    NotRandom,
    Broken,
}

impl From<Failure> for Problem {
    fn from(failure: Failure) -> Self {
        match failure {
            Failure::Full => Self::Full,
            Failure::Broken => Self::Broken,
        }
    }
}

/// Fills something with random numbers that nobody can guess.
pub type Random<'a> = &'a mut dyn FnMut(&mut [u8]) -> Result<(), Problem>;

/// Makes a new container with a new key. Whatever was in the storage is lost. The space for the
/// contents isn't touched, and should be filled through [`Contents`].
pub fn create(
    storage: &mut impl Storage,
    password: &[u8],
    cost: Cost,
    random: Random,
) -> Result<Key, Problem> {
    let mut key = Key::new([0; KEY]);
    random(&mut key[..])?;
    let mut header = Header::new(&key, random)?;
    let area = header.free_area()?;
    let slot = slot::lock(storage, area, &key, password, cost, random)?;
    header.set_slot("0", slot)?;
    storage.flush()?;
    header.write(storage, random)?;
    Ok(key)
}

/// Finds the key with a password.
pub fn unlock(storage: &mut impl Storage, password: &[u8]) -> Result<Key, Problem> {
    let (header, _) = Header::read(storage)?;
    Ok(find_key(storage, &header, password)?.1)
}

fn find_key(
    storage: &mut impl Storage,
    header: &Header,
    password: &[u8],
) -> Result<(alloc::string::String, Key), Problem> {
    let mut problem = Problem::WrongPassword;
    for (name, slot) in header.slots()? {
        // One for another way to unlock is no reason to give up.
        match slot::unlock(storage, &slot, password) {
            Ok(key) if header.is_key(&key)? => return Ok((name, key)),
            Ok(_) | Err(Problem::Unsupported) => {}
            Err(other) => problem = other,
        }
    }
    Err(problem)
}

/// Replaces a password. Other ways to unlock stay as they are, and so do the contents.
///
/// If the computer stops in the middle, the old or the new password works.
pub fn change_password(
    storage: &mut impl Storage,
    old: &[u8],
    new: &[u8],
    cost: Cost,
    random: Random,
) -> Result<(), Problem> {
    let (mut header, are_same) = Header::read(storage)?;
    let (name, key) = find_key(storage, &header, old)?;
    if !are_same {
        // Or the other one could still need what is overwritten below.
        header.write(storage, random)?;
    }
    let area = header.free_area()?;
    let slot = slot::lock(storage, area, &key, new, cost, random)?;
    storage.flush()?;
    header.set_slot(&name, slot)?;
    header.write(storage, random)?;
    wipe_unused(storage, &header, random)
}

/// Overwrites what older key slots left behind.
fn wipe_unused(
    storage: &mut impl Storage,
    header: &Header,
    random: Random,
) -> Result<(), Problem> {
    for area in header.unused_areas()? {
        wipe(storage, area, random)?;
    }
    Ok(storage.flush()?)
}

fn wipe(
    storage: &mut impl Storage,
    range: core::ops::Range<u64>,
    random: Random,
) -> Result<(), Problem> {
    let mut noise = [0; BLOCK];
    for at in range.step_by(BLOCK) {
        random(&mut noise)?;
        storage.write(at, &noise)?;
    }
    Ok(())
}

/// Destroys all copies of the key in a container. What it had is lost for good, even for
/// someone who knows the password, unless they have a copy of the header.
pub fn destroy(storage: &mut impl Storage, random: Random) -> Result<(), Problem> {
    wipe(storage, 0..CONTENTS, random)?;
    Ok(storage.flush()?)
}

/// Gets ready to read and write what is in a container. The key must be the right one.
pub fn open(storage: &mut impl Storage, key: &Key) -> Result<Contents, Problem> {
    let (header, _) = Header::read(storage)?;
    if !header.is_key(key)? {
        return Err(Problem::WrongPassword);
    }
    Ok(Contents::new(key, header.contents()?))
}

/// Memory of that size, or none, without giving up the program.
fn room<T: Clone>(value: T, count: usize) -> Result<Vec<T>, Problem> {
    let mut all = Vec::new();
    all.try_reserve_exact(count)
        .map_err(|_| Problem::NoMemory)?;
    all.resize(count, value);
    Ok(all)
}

const _: () = assert!(CONTENTS > 2 * HEADER as u64);
