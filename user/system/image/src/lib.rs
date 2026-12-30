//! Versions of the system as container images: what is in them, and how to ask a registry for
//! one. `cargo xtask` and the command `system` use this. The service that changes the disk
//! never reads any of that, so it doesn't have this code either.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod archive;
pub mod distro;
pub mod layers;
pub mod registry;
#[cfg(test)]
mod tests;
