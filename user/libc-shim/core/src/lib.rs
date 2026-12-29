//! The parts of a C library that only compute something, so that they can be
//! tested on any computer: `printf`, and reading numbers.

#![cfg_attr(not(test), no_std)]

pub mod format;
pub mod number;

#[cfg(test)]
mod tests;
