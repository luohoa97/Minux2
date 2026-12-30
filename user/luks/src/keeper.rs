//! Passwords that only work together with something outside of the container, such as a TPM.
//!
//! That has a random secret, and only gives it to someone with the right answer. Both the
//! answer and the other half of the key come from the password, by the same slow hash:
//!
//! ```text
//! password --Argon2id--> answer, half
//! keeper(answer) = secret
//! HMAC-SHA256(secret, half) = what unlocks the key slot
//! ```
//!
//! So neither the container nor the keeper is enough. Someone with only the container has
//! nothing to check a guess with. Someone who broke the keeper open, and has all that's in it,
//! still has to guess the password, and each guess is as expensive as without a keeper.
//!
//! What the container knows about this is in tokens, which the format has for such things.
//! Other programs leave those alone.

use crate::{
    Cost, Problem, Random,
    slot::{SALT, decode, derive},
};
use pbkdf2::hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use zeroize::Zeroizing;

/// How long a secret is, and an answer.
pub const SECRET: usize = 32;
pub type Secret = Zeroizing<[u8; SECRET]>;

const KEPT: &str = "minux-tpm";
const RECOVERY: &str = "minux-recovery";

/// Keeps secrets.
pub trait Keeper {
    /// Keeps one, and returns where.
    fn keep(&mut self, answer: &Secret, secret: &Secret) -> Result<u32, Problem>;
    /// Returns it to who has the right answer. It must slow down those who guess.
    fn get(&mut self, place: u32, answer: &Secret) -> Result<Secret, Problem>;
    fn forget(&mut self, place: u32) -> Result<(), Problem>;
}

/// The answer and the other half.
fn split(password: &[u8], salt: &[u8], cost: Cost) -> Result<[Secret; 2], Problem> {
    let whole = derive(password, salt, cost)?;
    let mut parts = [Secret::new([0; SECRET]), Secret::new([0; SECRET])];
    for (part, from) in parts.iter_mut().zip(whole.chunks(SECRET)) {
        part.copy_from_slice(from);
    }
    Ok(parts)
}

fn combine(secret: &Secret, half: &Secret) -> Secret {
    let mut mac = Hmac::<Sha256>::new_from_slice(&secret[..]).expect("any length is fine");
    mac.update(&half[..]);
    Secret::new(mac.finalize().into_bytes().into())
}

/// Gives the keeper a new secret. Returns the token for the key slot, where the secret is, and
/// what unlocks the slot.
pub(crate) fn keep(
    keeper: &mut dyn Keeper,
    slot: &str,
    password: &[u8],
    cost: Cost,
    random: Random,
) -> Result<(Value, u32, Secret), Problem> {
    let mut salt = [0; SALT];
    random(&mut salt)?;
    let mut secret = Secret::new([0; SECRET]);
    random(&mut secret[..])?;
    let [answer, half] = split(password, &salt, cost)?;
    let place = keeper.keep(&answer, &secret)?;
    let token = json!({
        "type": KEPT,
        "keyslots": [slot],
        "place": place,
        "kdf": cost.write(&salt),
    });
    Ok((token, place, combine(&secret, &half)))
}

/// What unlocks the key slot of this token.
pub(crate) fn get(
    keeper: Option<&mut (dyn Keeper + '_)>,
    token: &Value,
    password: &[u8],
) -> Result<Secret, Problem> {
    let keeper = keeper.ok_or(Problem::NoKeeper)?;
    let place = place(token).ok_or(Problem::Damaged)?;
    let kdf = &token["kdf"];
    if kdf["type"] != "argon2id" {
        return Err(Problem::Unsupported);
    }
    let [answer, half] = split(password, &decode(&kdf["salt"])?, Cost::read(kdf)?)?;
    Ok(combine(&keeper.get(place, &answer)?, &half))
}

/// The token of the slot for the recovery password.
pub(crate) fn recovery(slot: &str) -> Value {
    json!({ "type": RECOVERY, "keyslots": [slot] })
}

pub(crate) fn place(token: &Value) -> Option<u32> {
    token["place"].as_u64()?.try_into().ok()
}

pub(crate) fn is_kept(token: &Value) -> bool {
    token["type"] == KEPT
}

pub(crate) fn is_recovery(token: &Value) -> bool {
    token["type"] == RECOVERY
}

pub(crate) fn is_ours(token: &Value) -> bool {
    is_kept(token) || is_recovery(token)
}
