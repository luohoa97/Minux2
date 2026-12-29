//! AES-256 with the instructions that CPUs have for it, for programs without a C library.
//!
//! The crate `aes` has code for that too, but never uses it on a target without an operating
//! system, and Rust can't compile it well for such a target. So this has the one file of Mbed
//! TLS with that, which is written in assembly. It fits wherever `aes` does.

#![no_std]

#[cfg(test)]
mod tests;

use cipher::{
    AlgorithmName, Block, BlockCipherDecBackend, BlockCipherDecClosure, BlockCipherDecrypt,
    BlockCipherEncBackend, BlockCipherEncClosure, BlockCipherEncrypt, BlockSizeUser,
    ParBlocksSizeUser,
    consts::{U1, U16},
    inout::InOut,
};
use core::{ffi::c_int, fmt};
use zeroize::Zeroize;

pub const KEY: usize = 32;
const ROUNDS: usize = 14;
/// The words of all round keys, and of one more that the code makes and nobody uses.
const WORDS: usize = 68;

/// `mbedtls_aes_context`.
#[repr(C)]
struct Context {
    rounds: c_int,
    /// Where the round keys start in `keys`.
    start: usize,
    keys: [u32; WORDS],
}

const DECRYPT: c_int = 0;
const ENCRYPT: c_int = 1;
/// The bit for these instructions in what the CPU says about itself.
const HAS_AES: u32 = 1 << 25;

unsafe extern "C" {
    safe fn mbedtls_aesni_has_support(what: u32) -> c_int;
    fn mbedtls_aesni_setkey_enc(keys: *mut u8, key: *const u8, bits: usize) -> c_int;
    fn mbedtls_aesni_inverse_key(inverse: *mut u8, keys: *const u8, rounds: c_int);
    fn mbedtls_aesni_crypt_ecb(
        context: *const Context,
        mode: c_int,
        input: *const u8,
        output: *mut u8,
    ) -> c_int;
}

/// A key, ready for use in both directions. It's wiped at the end.
pub struct Aes256 {
    encrypt: Context,
    decrypt: Context,
}

impl Aes256 {
    /// Only works if the CPU has the instructions.
    pub fn new(key: &[u8; KEY]) -> Option<Self> {
        if mbedtls_aesni_has_support(HAS_AES) == 0 {
            return None;
        }
        let context = || Context {
            rounds: ROUNDS as c_int,
            start: 0,
            keys: [0; WORDS],
        };
        let mut new = Self {
            encrypt: context(),
            decrypt: context(),
        };
        let keys = new.encrypt.keys.as_mut_ptr().cast();
        // SAFETY: there is room for all round keys, and the CPU can do this.
        let result = unsafe { mbedtls_aesni_setkey_enc(keys, key.as_ptr(), 8 * KEY) };
        assert_eq!(result, 0, "the size of the key is right");
        let inverse = new.decrypt.keys.as_mut_ptr().cast();
        // SAFETY: as above.
        unsafe { mbedtls_aesni_inverse_key(inverse, keys, ROUNDS as c_int) };
        Some(new)
    }

    fn crypt(context: &Context, mode: c_int, mut block: InOut<Block<Self>>) {
        let input = block.get_in().as_ptr();
        let output = block.get_out().as_mut_ptr();
        // SAFETY: both have 16 bytes and may be the same, because this reads all of the input
        // before it writes. `new` checked the CPU, and the context has all round keys.
        let result = unsafe { mbedtls_aesni_crypt_ecb(context, mode, input, output) };
        debug_assert_eq!(result, 0, "it can't fail");
    }
}

impl Drop for Aes256 {
    fn drop(&mut self) {
        self.encrypt.keys.zeroize();
        self.decrypt.keys.zeroize();
    }
}

impl BlockSizeUser for Aes256 {
    type BlockSize = U16;
}

impl ParBlocksSizeUser for Aes256 {
    type ParBlocksSize = U1;
}

impl BlockCipherEncBackend for Aes256 {
    fn encrypt_block(&self, block: InOut<Block<Self>>) {
        Self::crypt(&self.encrypt, ENCRYPT, block);
    }
}

impl BlockCipherDecBackend for Aes256 {
    fn decrypt_block(&self, block: InOut<Block<Self>>) {
        Self::crypt(&self.decrypt, DECRYPT, block);
    }
}

impl BlockCipherEncrypt for Aes256 {
    fn encrypt_with_backend(&self, f: impl BlockCipherEncClosure<BlockSize = U16>) {
        f.call(self);
    }
}

impl BlockCipherDecrypt for Aes256 {
    fn decrypt_with_backend(&self, f: impl BlockCipherDecClosure<BlockSize = U16>) {
        f.call(self);
    }
}

impl AlgorithmName for Aes256 {
    fn write_alg_name(f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("Aes256")
    }
}
