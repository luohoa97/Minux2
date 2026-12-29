//! What the list keeps instead of a password. Nobody can get the password back from it, and
//! trying many is slow, because each try needs 19 MB of memory and a moment.

use alloc::string::{String, ToString};
use argon2::{
    Argon2,
    password_hash::{PasswordVerifier, phc::PasswordHash},
};

/// How many random bytes make two equal passwords look different.
pub const SALT: usize = 16;

/// In the usual text form, which also says how it was made. So a later version can use more
/// memory, and still check the old ones.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hash(String);

impl Hash {
    /// Nothing for an empty password, or if there isn't enough memory. `salt` must be random.
    pub fn new(password: &[u8], salt: &[u8; SALT]) -> Option<Self> {
        use argon2::PasswordHasher;
        if password.is_empty() {
            return None;
        }
        // The default is Argon2id with what OWASP recommends: 19 MiB, and two rounds.
        let hash = Argon2::default().hash_password_with_salt(password, salt);
        Some(Self(hash.ok()?.to_string()))
    }

    pub fn read(text: &str) -> Option<Self> {
        let hash = PasswordHash::new(text).ok()?;
        // Without these, no password would fit.
        let is_whole =
            hash.algorithm.as_str() == "argon2id" && hash.salt.is_some() && hash.hash.is_some();
        is_whole.then(|| Self(text.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn fits(&self, password: &[u8]) -> bool {
        let hash = PasswordHash::new(&self.0);
        hash.is_ok_and(|hash| Argon2::default().verify_password(password, &hash).is_ok())
    }
}
