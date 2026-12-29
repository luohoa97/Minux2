//! What is in a container, block by block.

use crate::Key;
use aes::{
    Aes256,
    cipher::{Array, KeyInit},
};
use xts_mode::{Xts128, get_tweak_default};

pub const BLOCK: usize = 4096;
/// Two keys for AES-256, as XTS needs them.
pub const KEY: usize = 64;

/// The unit in which the format counts, whatever the size of the blocks.
const SECTOR: usize = 512;

pub(crate) fn cipher(key: &[u8; KEY]) -> Xts128<Aes256> {
    let new = |half: &[u8]| Aes256::new(&Array(core::array::from_fn(|i| half[i])));
    Xts128::new(new(&key[..KEY / 2]), new(&key[KEY / 2..]))
}

/// Has the key, and wipes it at the end.
pub struct Contents {
    cipher: Xts128<Aes256>,
    start: u64,
}

impl Contents {
    pub(crate) fn new(key: &Key, start: u64) -> Self {
        Self {
            cipher: cipher(key),
            start,
        }
    }

    /// Where a block is in the container.
    pub fn place(&self, block: u32) -> u64 {
        self.start + u64::from(block) * BLOCK as u64
    }

    /// The same block has the same tweak every time.
    fn tweak(block: u32) -> u128 {
        u128::from(block) * (BLOCK / SECTOR) as u128
    }

    pub fn encrypt(&self, block: u32, data: &mut [u8; BLOCK]) {
        let tweak = get_tweak_default(Self::tweak(block));
        self.cipher.encrypt_sector(data, tweak);
    }

    pub fn decrypt(&self, block: u32, data: &mut [u8; BLOCK]) {
        let tweak = get_tweak_default(Self::tweak(block));
        self.cipher.decrypt_sector(data, tweak);
    }
}
