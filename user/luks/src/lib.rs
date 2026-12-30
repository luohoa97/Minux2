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
mod keeper;
mod sectors;
mod slot;
#[cfg(test)]
mod tests;

pub use keeper::{Keeper, SECRET, Secret};
pub use sectors::{BLOCK, Contents, KEY};
pub use slot::Cost;
use zeroize::Zeroizing;

use alloc::{vec, vec::Vec};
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
    /// The [`Keeper`] that has a part of the key isn't there, or it's another one.
    NoKeeper,
    /// The [`Keeper`] doesn't take any password for a while.
    TooOften,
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

/// What a password doesn't have to do alone.
pub struct Help<'a> {
    /// Has a part of the key, so that nobody can guess the password without it. Some computers
    /// have none.
    pub keeper: Option<&'a mut dyn Keeper>,
    /// Another password that works without the keeper. It must be a random one with at least
    /// 128 bits, because nothing slows down guesses at it.
    pub recovery: &'a [u8],
}

/// Makes a new container with a new key. Whatever was in the storage is lost. The space for the
/// contents isn't touched, and should be filled through [`Contents`].
pub fn create(
    storage: &mut impl Storage,
    password: &[u8],
    cost: Cost,
    help: Option<Help>,
    random: Random,
) -> Result<Key, Problem> {
    let mut key = Key::new([0; KEY]);
    random(&mut key[..])?;
    let mut header = Header::new(&key, random)?;
    let new = add_ways(
        storage,
        &mut header,
        "0",
        &key,
        password,
        cost,
        help,
        random,
    )?;
    if let Err(problem) = finish(storage, &mut header, random) {
        new.undo();
        return Err(problem);
    }
    Ok(key)
}

fn finish(storage: &mut impl Storage, header: &mut Header, random: Random) -> Result<(), Problem> {
    storage.flush()?;
    header.write(storage, random)
}

/// What [`add_ways`] did outside of the container.
struct Added<'a> {
    kept: Option<(&'a mut dyn Keeper, u32)>,
    has_new_recovery: bool,
}

impl Added<'_> {
    /// Nobody needs that any more. If this doesn't work, it only takes some room.
    fn undo(self) {
        if let Some((keeper, place)) = self.kept {
            let _ = keeper.forget(place);
        }
    }
}

/// Lets a password unlock the container, in the slot with this name, and the recovery password
/// too if there is none yet. Someone still has to write the header.
#[expect(clippy::too_many_arguments, reason = "they have nothing in common")]
fn add_ways<'a>(
    storage: &mut impl Storage,
    header: &mut Header,
    name: &str,
    key: &Key,
    password: &[u8],
    cost: Cost,
    help: Option<Help<'a>>,
    random: Random,
) -> Result<Added<'a>, Problem> {
    let mut added = Added {
        kept: None,
        has_new_recovery: false,
    };
    let Some(Help { keeper, recovery }) = help else {
        let area = header.free_area()?;
        let slot = slot::lock(storage, area, key, password, cost, random)?;
        header.set_slot(name, slot)?;
        header.remove_token(name)?;
        return Ok(added);
    };
    let (token, password, cost) = match keeper {
        Some(keeper) => {
            let (token, place, secret) = keeper::keep(keeper, name, password, cost, random)?;
            added.kept = Some((keeper, place));
            (Some(token), Zeroizing::new(secret.to_vec()), Cost::RANDOM)
        }
        None => (None, Zeroizing::new(password.to_vec()), cost),
    };
    let add = || {
        let area = header.free_area()?;
        let slot = slot::lock(storage, area, key, &password, cost, random)?;
        header.set_slot(name, slot)?;
        match token {
            Some(token) => header.set_token(name, token)?,
            None => header.remove_token(name)?,
        }
        if header.recovery()?.is_none() {
            add_recovery(storage, header, key, recovery, random)?;
            return Ok(true);
        }
        Ok(false)
    };
    match add() {
        Ok(is_new) => added.has_new_recovery = is_new,
        Err(problem) => {
            added.undo();
            return Err(problem);
        }
    }
    Ok(added)
}

/// Lets a recovery password unlock the container, in place of the one from before.
fn add_recovery(
    storage: &mut impl Storage,
    header: &mut Header,
    key: &Key,
    recovery: &[u8],
    random: Random,
) -> Result<(), Problem> {
    let name = match header.recovery()? {
        Some(name) => name,
        None => header.free_name()?,
    };
    let area = header.free_area()?;
    let slot = slot::lock(storage, area, key, recovery, Cost::RANDOM, random)?;
    header.set_slot(&name, slot)?;
    header.set_token(&name, keeper::recovery(&name))
}

/// Finds the key with a password. If a keeper has a part of the key, that must be there, or
/// the password must be the one for recovery.
pub fn unlock(
    storage: &mut impl Storage,
    password: &[u8],
    keeper: Option<&mut dyn Keeper>,
) -> Result<Key, Problem> {
    let (header, _) = Header::read(storage)?;
    Ok(find_key(storage, &header, password, keeper)?.1)
}

/// Whether a keeper has a part of the key. Then the password alone doesn't open the container.
pub fn has_keeper(storage: &mut impl Storage) -> Result<bool, Problem> {
    let (header, _) = Header::read(storage)?;
    Ok(header.kept()?.is_some())
}

fn find_key(
    storage: &mut impl Storage,
    header: &Header,
    password: &[u8],
    mut keeper: Option<&mut dyn Keeper>,
) -> Result<(alloc::string::String, Key), Problem> {
    let mut problem = Problem::WrongPassword;
    let recovery = header.recovery()?;
    let mut slots = header.slots()?;
    // That one is quick, and then nobody has to ask the keeper, who counts.
    slots.sort_by_key(|(name, _)| recovery.as_ref() != Some(name));
    for (name, slot) in slots {
        let password = match header.token(&name)? {
            Some(token) if keeper::is_kept(token) => {
                match keeper::get(keeper.as_deref_mut(), token, password) {
                    Ok(password) => Zeroizing::new(password.to_vec()),
                    Err(other) => {
                        problem = other;
                        continue;
                    }
                }
            }
            _ => Zeroizing::new(password.to_vec()),
        };
        // One for another way to unlock is no reason to give up.
        match slot::unlock(storage, &slot, &password) {
            Ok(key) if header.is_key(&key)? => return Ok((name, key)),
            Ok(_) | Err(Problem::Unsupported) => {}
            Err(other) => problem = other,
        }
    }
    Err(problem)
}

/// Replaces a password. Other ways to unlock stay as they are, and so do the contents. The old
/// password can be the one for recovery, which stays too.
///
/// Returns whether there is a new password for recovery, which is the case if there was none.
/// Without a keeper, the password alone unlocks the container from now on.
///
/// If the computer stops in the middle, the old or the new password works.
pub fn change_password(
    storage: &mut impl Storage,
    old: &[u8],
    new: &[u8],
    cost: Cost,
    mut help: Option<Help>,
    random: Random,
) -> Result<bool, Problem> {
    let (mut header, are_same) = Header::read(storage)?;
    let keeper = help.as_mut().and_then(|help| help.keeper.as_deref_mut());
    let (mut name, key) = find_key(storage, &header, old, keeper.map(|k| k as _))?;
    if !are_same {
        // Or the other one could still need what is overwritten below.
        header.write(storage, random)?;
    }
    if header.recovery()?.as_ref() == Some(&name) {
        name = match header.kept()? {
            Some(kept) => kept,
            None => header.free_name()?,
        };
    }
    let place = header.token(&name)?.and_then(keeper::place);
    let added = add_ways(storage, &mut header, &name, &key, new, cost, help, random)?;
    // If this fails, one copy of the header may have the new password already, so the keeper goes
    // on with both.
    finish(storage, &mut header, random)?;
    if let (Some((keeper, new)), Some(old)) = (added.kept, place)
        // It can be another keeper than before, which by chance chose the same place.
        && new != old
    {
        // Copies of the old header are worth nothing after this. The new password works in
        // any case.
        let _ = keeper.forget(old);
    }
    wipe_unused(storage, &header, random)?;
    Ok(added.has_new_recovery)
}

/// Replaces the password for recovery, or adds one. The old one opens nothing any more, except in
/// a copy that someone made of the container before. If the computer stops in the middle, one of
/// the two works, and all other passwords do in any case.
pub fn change_recovery(
    storage: &mut impl Storage,
    password: &[u8],
    recovery: &[u8],
    keeper: Option<&mut dyn Keeper>,
    random: Random,
) -> Result<(), Problem> {
    let (mut header, are_same) = Header::read(storage)?;
    let (_, key) = find_key(storage, &header, password, keeper)?;
    if !are_same {
        // Or the other one could still need what is overwritten below.
        header.write(storage, random)?;
    }
    add_recovery(storage, &mut header, &key, recovery, random)?;
    finish(storage, &mut header, random)?;
    wipe_unused(storage, &header, random)
}

/// Overwrites what older key slots left behind.
fn wipe_unused(storage: &mut impl Storage, header: &Header, random: Random) -> Result<(), Problem> {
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
    let mut noise = vec![0; BLOCK];
    for at in range.step_by(BLOCK) {
        random(&mut noise)?;
        storage.write(at, &noise)?;
    }
    Ok(())
}

/// Destroys all copies of the key in a container. What it had is lost for good, even for
/// someone who knows the password, unless they have a copy of the header. If a keeper has a part
/// of the key and is there, such a copy is worth nothing either, except with the password for
/// recovery.
pub fn destroy(
    storage: &mut impl Storage,
    keeper: Option<&mut dyn Keeper>,
    random: Random,
) -> Result<(), Problem> {
    // A damaged header is no reason to keep the rest.
    let place = Header::read(storage).and_then(|(header, _)| {
        let name = header.kept()?.ok_or(Problem::NoKeeper)?;
        Ok(header.token(&name)?.and_then(keeper::place))
    });
    if let (Some(keeper), Ok(Some(place))) = (keeper, place) {
        let _ = keeper.forget(place);
    }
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
