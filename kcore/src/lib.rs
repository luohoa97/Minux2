//! Kernel logic that needs neither asm nor hardware, so Kani can check it.
//!
//! The kernel crate applies what this crate decides. Proofs live next to the
//! code they cover, and `cargo xtask verify` runs them.

#![no_std]
#![forbid(unsafe_code)]

pub mod capability;
pub mod frame;
pub mod ipc;
pub mod object;
pub mod paging;
pub mod schedule;
pub mod space;
