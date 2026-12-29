//! What the network service does with calls and packets. It has no `unsafe`, and makes
//! no syscalls, so all of it also runs on your computer, in tests.
//!
//! [smoltcp](https://github.com/smoltcp-rs/smoltcp) knows the protocols. This decides
//! who may use them for what.

#![no_std]
#![forbid(unsafe_code)]

pub mod rules;
pub mod stack;
#[cfg(test)]
mod tests;
