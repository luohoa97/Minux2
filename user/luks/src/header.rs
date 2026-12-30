//! The header: what a container is, as JSON, twice.
//!
//! Each of the two copies has a checksum and a number that goes up with each change. They are
//! written one after the other, so one of them is whole at any time.

use crate::{
    CONTENTS, Key, Problem, Random, Storage, keeper,
    sectors::{BLOCK, KEY},
    slot::{AREA, decode, encode, get_number},
};
use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::ops::Range;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// How large a copy is that this makes: a binary part of 4 KiB, and then the JSON.
pub(crate) const HEADER: usize = 16 << 10;
const BINARY: usize = 4096;
/// The other sizes that the format allows go up to 4 MiB. This reads the ones up to here.
const MAX_HEADER: usize = 128 << 10;

const FIRST: &[u8; 6] = b"LUKS\xba\xbe";
const SECOND: &[u8; 6] = b"SKUL\xba\xbe";
const VERSION: u16 = 2;

// Where things are in the binary part. Numbers have the highest byte first.
const SIZE_AT: usize = 8;
const NUMBER_AT: usize = 16;
const ALGORITHM_AT: usize = 72;
const SALT: Range<usize> = 104..168;
const ID_AT: usize = 168;
const OFFSET_AT: usize = 256;
const SUM: Range<usize> = 448..512;
const HASH: usize = 32;

/// Random keys need no slow hash.
const DIGEST_ROUNDS: u32 = 1000;
const MAX_ROUNDS: u64 = 10_000_000;

pub(crate) struct Header {
    /// The binary part of the first copy. It isn't on the stack, because programs have little
    /// of that.
    binary: Vec<u8>,
    size: usize,
    json: Value,
}

fn get64(bytes: &[u8], at: usize) -> u64 {
    u64::from_be_bytes(core::array::from_fn(|i| bytes[at + i]))
}

impl Header {
    /// One for a new container, without any key slots.
    pub fn new(key: &Key, random: Random) -> Result<Self, Problem> {
        let mut binary = vec![0; BINARY];
        binary[6..8].copy_from_slice(&VERSION.to_be_bytes());
        binary[SIZE_AT..][..8].copy_from_slice(&(HEADER as u64).to_be_bytes());
        binary[ALGORITHM_AT..][..6].copy_from_slice(b"sha256");
        let mut id = [0; 16];
        random(&mut id)?;
        // Marks it as a random UUID.
        id[6] = id[6] & 0x0f | 0x40;
        id[8] = id[8] & 0x3f | 0x80;
        let mut text = String::new();
        for (i, byte) in id.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                text.push('-');
            }
            text += &format!("{byte:02x}");
        }
        binary[ID_AT..][..text.len()].copy_from_slice(text.as_bytes());

        let mut salt = [0; HASH];
        random(&mut salt)?;
        let digest = digest(key, &salt, DIGEST_ROUNDS);
        let json = json!({
            "keyslots": {},
            "tokens": {},
            "segments": { "0": {
                "type": "crypt",
                "offset": CONTENTS.to_string(),
                "size": "dynamic",
                "iv_tweak": "0",
                "encryption": "aes-xts-plain64",
                "sector_size": BLOCK,
            } },
            "digests": { "0": {
                "type": "pbkdf2",
                "keyslots": [],
                "segments": ["0"],
                "hash": "sha256",
                "iterations": DIGEST_ROUNDS,
                "salt": encode(&salt),
                "digest": encode(&digest),
            } },
            "config": {
                "json_size": (HEADER - BINARY).to_string(),
                "keyslots_size": (CONTENTS - 2 * HEADER as u64).to_string(),
            },
        });
        Ok(Self {
            binary,
            size: HEADER,
            json,
        })
    }

    /// Reads the newer one of the copies that are whole. Also says whether both are the same.
    pub fn read(storage: &mut impl Storage) -> Result<(Self, bool), Problem> {
        let first = Self::read_copy(storage, 0, FIRST)?;
        let second = match &first {
            Some(first) => Self::read_copy(storage, first.size, SECOND)?,
            None => {
                // Without the first one, nobody knows where the other is.
                let mut found = None;
                let mut size = HEADER;
                while found.is_none() && size <= MAX_HEADER {
                    found = Self::read_copy(storage, size, SECOND)?;
                    size *= 2;
                }
                found
            }
        };
        let number = |copy: &Self| get64(&copy.binary, NUMBER_AT);
        let (header, are_same) = match (first, second) {
            (Some(a), Some(b)) if number(&a) == number(&b) => (a, true),
            (Some(a), Some(b)) if number(&a) < number(&b) => (b, false),
            (Some(a), _) => (a, false),
            (None, Some(b)) => (b, false),
            (None, None) => return Err(Problem::Damaged),
        };
        // Such a container needs something that this can't do, or isn't finished.
        if !header.json["config"]["requirements"].is_null() {
            return Err(Problem::Unsupported);
        }
        Ok((header, are_same))
    }

    fn read_copy(
        storage: &mut impl Storage,
        at: usize,
        magic: &[u8; 6],
    ) -> Result<Option<Self>, Problem> {
        let mut binary = vec![0; BINARY];
        storage.read(at as u64, &mut binary)?;
        let size = get64(&binary, SIZE_AT) as usize;
        if binary[..6] != *magic
            || binary[6..8] != VERSION.to_be_bytes()
            || !size.is_power_of_two()
            || !(HEADER..=MAX_HEADER).contains(&size)
            || get64(&binary, OFFSET_AT) != at as u64
            || !binary[ALGORITHM_AT..].starts_with(b"sha256\0")
        {
            return Ok(None);
        }
        let mut text = vec![0; size - BINARY];
        storage.read((at + BINARY) as u64, &mut text)?;
        if checksum(&binary, &text) != binary[SUM][..HASH] {
            return Ok(None);
        }
        let end = text.iter().position(|byte| *byte == 0);
        let json = serde_json::from_slice(&text[..end.unwrap_or(text.len())]);
        Ok(json.ok().map(|json| Self { binary, size, json }))
    }

    /// Writes both copies as a new version.
    pub fn write(&mut self, storage: &mut impl Storage, random: Random) -> Result<(), Problem> {
        let number = get64(&self.binary, NUMBER_AT) + 1;
        self.binary[NUMBER_AT..][..8].copy_from_slice(&number.to_be_bytes());
        let mut text = self.json.to_string().into_bytes();
        // One zero must be at the end.
        if text.len() >= self.size - BINARY {
            return Err(Problem::NoSlot);
        }
        text.resize(self.size - BINARY, 0);
        for (at, magic) in [(0, FIRST), (self.size, SECOND)] {
            let binary = &mut self.binary;
            binary[..6].copy_from_slice(magic);
            binary[OFFSET_AT..][..8].copy_from_slice(&(at as u64).to_be_bytes());
            random(&mut binary[SALT])?;
            let sum = checksum(binary, &text);
            binary[SUM].fill(0);
            binary[SUM][..HASH].copy_from_slice(&sum);
            let mut whole = binary.clone();
            whole.extend(&text);
            storage.write(at as u64, &whole)?;
            storage.flush()?;
        }
        Ok(())
    }

    #[cfg(test)]
    pub fn replace(&mut self, path: &str, value: Value) {
        *self.json.pointer_mut(path).unwrap() = value;
    }

    fn objects<'a>(&'a self, name: &str) -> Result<&'a Map<String, Value>, Problem> {
        self.json[name].as_object().ok_or(Problem::Damaged)
    }

    /// The key slots with their names.
    pub fn slots(&self) -> Result<Vec<(String, Value)>, Problem> {
        let slots = self.objects("keyslots")?.iter();
        Ok(slots
            .map(|(name, slot)| (name.clone(), slot.clone()))
            .collect())
    }

    /// Adds or replaces a key slot.
    pub fn set_slot(&mut self, name: &str, slot: Value) -> Result<(), Problem> {
        let slots = self.json["keyslots"].as_object_mut();
        slots
            .ok_or(Problem::Damaged)?
            .insert(name.to_string(), slot);
        let (id, _) = self.find_digest()?;
        let list = self.json["digests"][id.as_str()]["keyslots"].as_array_mut();
        let list = list.ok_or(Problem::Damaged)?;
        if !list.iter().any(|other| other == name) {
            list.push(name.into());
        }
        Ok(())
    }

    /// A name that no key slot has.
    pub fn free_name(&self) -> Result<String, Problem> {
        let slots = self.objects("keyslots")?;
        // The format has no more than 32.
        let mut names = (0..32).map(|i: u32| i.to_string());
        names
            .find(|name| !slots.contains_key(name))
            .ok_or(Problem::NoSlot)
    }

    /// What says how to use this key slot, if it isn't only a password.
    pub fn token(&self, slot: &str) -> Result<Option<&Value>, Problem> {
        let mut tokens = self.objects("tokens")?.values();
        Ok(tokens.find(|token| {
            let slots = token["keyslots"].as_array();
            keeper::is_ours(token) && slots.is_some_and(|all| all.iter().any(|name| name == slot))
        }))
    }

    /// Adds or replaces the token of a key slot.
    pub fn set_token(&mut self, slot: &str, token: Value) -> Result<(), Problem> {
        self.remove_token(slot)?;
        let tokens = self.json["tokens"].as_object_mut();
        let tokens = tokens.ok_or(Problem::Damaged)?;
        let mut names = (0..32).map(|i: u32| i.to_string());
        let name = names.find(|name| !tokens.contains_key(name));
        tokens.insert(name.ok_or(Problem::NoSlot)?, token);
        Ok(())
    }

    pub fn remove_token(&mut self, slot: &str) -> Result<(), Problem> {
        let tokens = self.json["tokens"].as_object_mut();
        tokens.ok_or(Problem::Damaged)?.retain(|_, token| {
            !(keeper::is_ours(token)
                && token["keyslots"]
                    .as_array()
                    .is_some_and(|all| all.iter().any(|name| name == slot)))
        });
        Ok(())
    }

    /// The key slot whose token is like that.
    fn slot_with(&self, is_it: fn(&Value) -> bool) -> Result<Option<String>, Problem> {
        let mut slots = self.objects("keyslots")?.keys();
        let found = slots.find(|name| self.token(name).is_ok_and(|token| token.is_some_and(is_it)));
        Ok(found.cloned())
    }

    /// The key slot for the recovery password.
    pub fn recovery(&self) -> Result<Option<String>, Problem> {
        self.slot_with(keeper::is_recovery)
    }

    /// The key slot that needs a keeper.
    pub fn kept(&self) -> Result<Option<String>, Problem> {
        self.slot_with(keeper::is_kept)
    }

    /// The part of the container that is for key slots.
    fn slots_area(&self) -> Result<Range<u64>, Problem> {
        let start = 2 * self.size as u64;
        let size = get_number(&self.json["config"]["keyslots_size"])?;
        let end = start.checked_add(size).ok_or(Problem::Damaged)?;
        match end <= self.contents()? {
            true => Ok(start..end),
            false => Err(Problem::Damaged),
        }
    }

    /// Everything there that no slot uses.
    pub fn unused_areas(&self) -> Result<Vec<Range<u64>>, Problem> {
        let mut used = Vec::new();
        for slot in self.objects("keyslots")?.values() {
            let area = &slot["area"];
            let start = get_number(&area["offset"])?;
            let end = start.checked_add(get_number(&area["size"])?);
            used.push(start..end.ok_or(Problem::Damaged)?);
        }
        used.sort_by_key(|area| area.start);
        let all = self.slots_area()?;
        let (mut unused, mut at) = (Vec::new(), all.start);
        for area in used {
            if area.start > at {
                unused.push(at..area.start.min(all.end));
            }
            at = at.max(area.end);
        }
        if at < all.end {
            unused.push(at..all.end);
        }
        Ok(unused)
    }

    pub fn free_area(&self) -> Result<Range<u64>, Problem> {
        let unused = self.unused_areas()?.into_iter();
        let mut fitting = unused.filter(|area| area.end - area.start >= AREA);
        let area = fitting.next().ok_or(Problem::NoSlot)?;
        Ok(area.start..area.start + AREA)
    }

    /// Where the contents start.
    pub fn contents(&self) -> Result<u64, Problem> {
        let segments = self.objects("segments")?;
        let segment = segments.get("0").ok_or(Problem::Unsupported)?;
        let supported = segments.len() == 1
            && segment["type"] == "crypt"
            && segment["size"] == "dynamic"
            && segment["iv_tweak"] == "0"
            && segment["encryption"] == "aes-xts-plain64"
            && segment["sector_size"] == BLOCK
            && segment["integrity"].is_null();
        if !supported {
            return Err(Problem::Unsupported);
        }
        get_number(&segment["offset"])
    }

    /// What tells whether a key is the one for the contents.
    fn find_digest(&self) -> Result<(String, &Value), Problem> {
        let mut digests = self.objects("digests")?.iter();
        let found = digests.find(|(_, digest)| {
            let segments = digest["segments"].as_array();
            segments.is_some_and(|all| all.iter().any(|segment| segment == "0"))
        });
        let (id, digest) = found.ok_or(Problem::Damaged)?;
        Ok((id.clone(), digest))
    }

    pub fn is_key(&self, key: &Key) -> Result<bool, Problem> {
        let (_, wanted) = self.find_digest()?;
        if wanted["type"] != "pbkdf2" || wanted["hash"] != "sha256" {
            return Err(Problem::Unsupported);
        }
        let rounds = wanted["iterations"].as_u64().filter(|n| *n <= MAX_ROUNDS);
        let rounds = rounds.ok_or(Problem::Unsupported)? as u32;
        let found = digest(key, &decode(&wanted["salt"])?, rounds);
        Ok(found.ct_eq(&decode(&wanted["digest"])?).into())
    }
}

fn digest(key: &[u8; KEY], salt: &[u8], rounds: u32) -> [u8; HASH] {
    pbkdf2::pbkdf2_hmac_array::<Sha256, HASH>(key, salt, rounds)
}

/// Covers everything but itself.
fn checksum(binary: &[u8], text: &[u8]) -> [u8; HASH] {
    let mut hash = Sha256::new();
    // As if there were zeros in the place of the result.
    hash.update(&binary[..SUM.start]);
    hash.update([0; SUM.end - SUM.start]);
    hash.update(&binary[SUM.end..]);
    hash.update(text);
    hash.finalize().into()
}
