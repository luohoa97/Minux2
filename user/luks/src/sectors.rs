//! What is in a container, block by block.

use crate::Key;
use aes::{Aes256, cipher::KeyInit};
use xts_mode::{Xts128, get_tweak_default};
use zeroize::Zeroizing;

pub const BLOCK: usize = 4096;
/// Two keys for AES-256, as XTS needs them.
pub const KEY: usize = 64;

/// The unit in which the format counts, whatever the size of the blocks.
const SECTOR: usize = 512;

/// The cipher with a key, which it wipes at the end.
pub(crate) enum Cipher {
    /// With the CPU's own instructions, which is about ten times faster.
    #[cfg(feature = "aesni")]
    Fast(Xts128<aesni::Aes256>),
    Slow(Xts128<Aes256>),
}

impl Cipher {
    pub fn new(key: &[u8; KEY]) -> Self {
        let half = |i| {
            let bytes = key.as_chunks::<{ KEY / 2 }>().0[i];
            Zeroizing::new(bytes)
        };
        let (first, second) = (half(0), half(1));
        #[cfg(feature = "aesni")]
        if let Some((first, second)) = aesni::Aes256::new(&first).zip(aesni::Aes256::new(&second)) {
            return Self::Fast(Xts128::new(first, second));
        }
        let new = |half: &[u8; KEY / 2]| Aes256::new(half.into());
        Self::Slow(Xts128::new(new(&first), new(&second)))
    }

    /// The sector number is the one that the format counts.
    pub fn encrypt(&self, sector: u128, data: &mut [u8]) {
        let tweak = get_tweak_default(sector);
        match self {
            #[cfg(feature = "aesni")]
            Self::Fast(cipher) => cipher.encrypt_sector(data, tweak),
            Self::Slow(cipher) => cipher.encrypt_sector(data, tweak),
        }
    }

    pub fn decrypt(&self, sector: u128, data: &mut [u8]) {
        let tweak = get_tweak_default(sector);
        match self {
            #[cfg(feature = "aesni")]
            Self::Fast(cipher) => cipher.decrypt_sector(data, tweak),
            Self::Slow(cipher) => cipher.decrypt_sector(data, tweak),
        }
    }
}

/// Has the key, and wipes it at the end.
pub struct Contents {
    cipher: Cipher,
    start: u64,
}

impl Contents {
    pub(crate) fn new(key: &Key, start: u64) -> Self {
        Self {
            cipher: Cipher::new(key),
            start,
        }
    }

    /// Where a block is in the container.
    pub fn place(&self, block: u32) -> u64 {
        self.start + u64::from(block) * BLOCK as u64
    }

    /// The same block has the same number every time, which goes into the encryption.
    fn sector(block: u32) -> u128 {
        u128::from(block) * (BLOCK / SECTOR) as u128
    }

    pub fn encrypt(&self, block: u32, data: &mut [u8; BLOCK]) {
        self.cipher.encrypt(Self::sector(block), data);
    }

    pub fn decrypt(&self, block: u32, data: &mut [u8; BLOCK]) {
        self.cipher.decrypt(Self::sector(block), data);
    }
}
