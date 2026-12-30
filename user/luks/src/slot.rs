//! Key slots: the key for the contents, encrypted with a password.
//!
//! The key is first spread over 4000 times its size, so that all of that is needed to put it
//! together again. If only a small part of an old slot is overwritten, the rest is worth nothing.

use crate::{
    Key, Problem, Random, Storage, room,
    sectors::{Cipher, KEY},
};
use alloc::{string::String, vec::Vec};
use argon2::{Algorithm, Argon2, Block, Params, Version};
use core::ops::Range;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

const STRIPES: usize = 4000;
/// How large the spread key is.
const SPREAD: usize = KEY * STRIPES;
const SECTOR: usize = 512;
const HASH: usize = 32;
pub(crate) const SALT: usize = 32;
const CIPHER: &str = "aes-xts-plain64";

/// No header may ask for more memory than this, in KiB, or for more rounds.
const MAX_MEMORY: u32 = 1 << 20;
const MAX_TIME: u32 = 1000;

/// How much room a slot takes.
pub(crate) const AREA: u64 = (SPREAD as u64).next_multiple_of(4096);

/// How much work one try of a password is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cost {
    /// In KiB.
    pub memory: u32,
    pub time: u32,
    pub lanes: u32,
}

impl Cost {
    /// What RFC 9106 recommends for computers that can't spare 2 GiB.
    pub const NORMAL: Self = Self {
        memory: 64 << 10,
        time: 3,
        lanes: 4,
    };
    /// For passwords that are random and long. Nobody can guess those anyway.
    pub(crate) const RANDOM: Self = Self {
        memory: 32,
        time: 4,
        lanes: 1,
    };
    /// Only for tests: this protects nothing.
    pub const NONE: Self = Self {
        memory: 32,
        time: 1,
        lanes: 1,
    };

    /// As the format has it.
    pub(crate) fn write(self, salt: &[u8]) -> Value {
        json!({
            "type": "argon2id",
            "time": self.time,
            "memory": self.memory,
            "cpus": self.lanes,
            "salt": encode(salt),
        })
    }

    pub(crate) fn read(from: &Value) -> Result<Self, Problem> {
        let number = |name: &str| {
            let number = from[name].as_u64().and_then(|n| u32::try_from(n).ok());
            number.ok_or(Problem::Damaged)
        };
        Ok(Self {
            memory: number("memory")?,
            time: number("time")?,
            lanes: number("cpus")?,
        })
    }
}

pub(crate) struct Slot {
    pub area: u64,
    cost: Cost,
    salt: Vec<u8>,
}

pub(crate) fn derive(password: &[u8], salt: &[u8], cost: Cost) -> Result<Key, Problem> {
    if cost.memory > MAX_MEMORY || cost.time > MAX_TIME {
        return Err(Problem::Unsupported);
    }
    let params = Params::new(cost.memory, cost.time, cost.lanes, Some(KEY));
    let params = params.map_err(|_| Problem::Unsupported)?;
    let mut memory = room(Block::new(), params.block_count())?;
    let mut key = Key::new([0; KEY]);
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let result = argon.hash_password_into_with_memory(password, salt, &mut key[..], &mut memory);
    memory.iter_mut().for_each(Zeroize::zeroize);
    result.map(|()| key).map_err(|_| Problem::Unsupported)
}

/// Mixes a stripe, so that each bit depends on all others of its hash.
fn diffuse(stripe: &mut [u8; KEY]) {
    for (i, part) in stripe.chunks_mut(HASH).enumerate() {
        let mut hash = Sha256::new();
        hash.update((i as u32).to_be_bytes());
        hash.update(&part[..]);
        part.copy_from_slice(&hash.finalize());
    }
}

/// What the last stripe is combined with.
fn mix(stripes: &[u8]) -> Key {
    let mut mixed = Key::new([0; KEY]);
    for stripe in stripes.as_chunks::<KEY>().0 {
        for (byte, other) in mixed.iter_mut().zip(stripe) {
            *byte ^= other;
        }
        diffuse(&mut mixed);
    }
    mixed
}

/// Encrypts a key with a password, and puts it in a free area.
pub(crate) fn lock(
    storage: &mut impl Storage,
    area: Range<u64>,
    key: &Key,
    password: &[u8],
    cost: Cost,
    random: Random,
) -> Result<Value, Problem> {
    let mut salt = [0; SALT];
    random(&mut salt)?;
    let mut spread = Zeroizing::new(room(0, SPREAD)?);
    let (first, last) = spread.split_at_mut(SPREAD - KEY);
    random(first)?;
    let mixed = mix(first);
    for ((to, a), b) in last.iter_mut().zip(mixed.iter()).zip(key.iter()) {
        *to = a ^ b;
    }
    let wrapping = Cipher::new(&*derive(password, &salt, cost)?);
    for (i, sector) in (0..).zip(spread.chunks_mut(SECTOR)) {
        wrapping.encrypt(i, sector);
    }
    storage.write(area.start, &spread)?;
    Ok(json!({
        "type": "luks2",
        "key_size": KEY,
        "af": { "type": "luks1", "stripes": STRIPES, "hash": "sha256" },
        "area": {
            "type": "raw",
            "offset": alloc::format!("{}", area.start),
            "size": alloc::format!("{AREA}"),
            "encryption": CIPHER,
            "key_size": KEY,
        },
        "kdf": cost.write(&salt),
    }))
}

/// Decrypts what is in a slot. With the wrong password, that's garbage.
pub(crate) fn unlock(
    storage: &mut impl Storage,
    slot: &Value,
    password: &[u8],
) -> Result<Key, Problem> {
    let slot = Slot::parse(slot)?;
    let mut spread = Zeroizing::new(room(0, SPREAD)?);
    storage.read(slot.area, &mut spread)?;
    let wrapping = Cipher::new(&*derive(password, &slot.salt, slot.cost)?);
    for (i, sector) in (0..).zip(spread.chunks_mut(SECTOR)) {
        wrapping.decrypt(i, sector);
    }
    let (first, last) = spread.split_at(SPREAD - KEY);
    let mut key = mix(first);
    for (byte, other) in key.iter_mut().zip(last) {
        *byte ^= other;
    }
    Ok(key)
}

impl Slot {
    fn parse(slot: &Value) -> Result<Self, Problem> {
        let is = |value: &Value, wanted: &str| value.as_str() == Some(wanted);
        let (af, area, kdf) = (&slot["af"], &slot["area"], &slot["kdf"]);
        let supported = is(&slot["type"], "luks2")
            && slot["key_size"] == KEY
            && is(&af["type"], "luks1")
            && af["stripes"] == STRIPES
            && is(&af["hash"], "sha256")
            && is(&area["type"], "raw")
            && is(&area["encryption"], CIPHER)
            && area["key_size"] == KEY
            && is(&kdf["type"], "argon2id");
        if !supported {
            return Err(Problem::Unsupported);
        }
        Ok(Self {
            area: get_number(&area["offset"])?,
            cost: Cost::read(kdf)?,
            salt: decode(&kdf["salt"])?,
        })
    }
}

/// The format has large numbers as text.
pub(crate) fn get_number(value: &Value) -> Result<u64, Problem> {
    let number = value.as_str().and_then(|text| text.parse().ok());
    number.ok_or(Problem::Damaged)
}

pub(crate) fn encode(bytes: &[u8]) -> String {
    use base64ct::{Base64, Encoding};
    Base64::encode_string(bytes)
}

pub(crate) fn decode(value: &Value) -> Result<Vec<u8>, Problem> {
    use base64ct::{Base64, Encoding};
    let text = value.as_str().ok_or(Problem::Damaged)?;
    Base64::decode_vec(text).map_err(|_| Problem::Damaged)
}
