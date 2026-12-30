//! SHA-256 with the instructions that CPUs have for it, for programs without a C library.
//!
//! The crate `sha2` has code for that too, but never uses it on a target without an operating
//! system, and Rust can't compile it well for such a target. So this part is in C. On a CPU
//! without those instructions, this is `sha2`.

#![no_std]

use core::{
    ffi::c_int,
    sync::atomic::{AtomicU8, Ordering},
};
use sha2::{Digest, Sha256};

#[cfg(not(without_c))]
unsafe extern "C" {
    safe fn minux_sha256_works() -> c_int;
    fn minux_sha256_add(state: *mut u32, data: *const u8, count: usize);
}

/// Nothing asks for the other one after this.
#[cfg(without_c)]
fn minux_sha256_works() -> c_int {
    0
}

/// # Safety
/// There is none, since this never runs.
#[cfg(without_c)]
unsafe fn minux_sha256_add(_: *mut u32, _: *const u8, _: usize) {
    unreachable!("without the C code, no CPU has the instructions")
}

const START: [u32; 8] = [
    0x6a09_e667,
    0xbb67_ae85,
    0x3c6e_f372,
    0xa54f_f53a,
    0x510e_527f,
    0x9b05_688c,
    0x1f83_d9ab,
    0x5be0_cd19,
];

/// The size of a block of this hash.
const PART: usize = 64;

/// The hash of some data.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    match is_fast() {
        true => fast(data),
        false => Sha256::digest(data).into(),
    }
}

/// Whether this CPU has the instructions. Asking it takes long in a virtual machine, so this
/// does it only once.
pub fn is_fast() -> bool {
    const UNKNOWN: u8 = 0;
    const NO: u8 = 1;
    const YES: u8 = 2;
    static ANSWER: AtomicU8 = AtomicU8::new(UNKNOWN);
    match ANSWER.load(Ordering::Relaxed) {
        UNKNOWN => {
            let works = minux_sha256_works() != 0;
            ANSWER.store(if works { YES } else { NO }, Ordering::Relaxed);
            works
        }
        answer => answer == YES,
    }
}

/// Only for CPUs that have the instructions.
fn fast(data: &[u8]) -> [u8; 32] {
    let mut state = START;
    let mut add = |parts: &[[u8; PART]]| {
        // SAFETY: the state has eight words, and there are that many parts. The caller
        // checked the CPU.
        unsafe { minux_sha256_add(state.as_mut_ptr(), parts.as_ptr().cast(), parts.len()) }
    };
    let (parts, rest) = data.as_chunks();
    add(parts);
    // The end: a one, zeros, and how many bits there were.
    let mut end = [0; 2 * PART];
    end[..rest.len()].copy_from_slice(rest);
    end[rest.len()] = 0x80;
    let size = if rest.len() < PART - 8 {
        PART
    } else {
        2 * PART
    };
    end[size - 8..size].copy_from_slice(&(data.len() as u64 * 8).to_be_bytes());
    add(end[..size].as_chunks().0);
    let mut hash = [0; 32];
    for (bytes, word) in hash.as_chunks_mut().0.iter_mut().zip(state) {
        *bytes = word.to_be_bytes();
    }
    hash
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::{println, vec::Vec};

    #[test]
    fn is_the_same_hash() {
        if !is_fast() {
            println!("this CPU can't do it");
        }
        let data: Vec<u8> = (0..5000u32).map(|i| (i * i >> 3) as u8).collect();
        // Every way to end, and at places that no register likes.
        for length in (0..300).chain([4096, 4999]) {
            let data = &data[length % 2..][..length];
            assert_eq!(
                sha256(data),
                <[u8; 32]>::from(Sha256::digest(data)),
                "{length}"
            );
        }
    }
}
