//! The rules of the file service: what files and directories there are, and who
//! may do what with them. Nothing here is specific to Minux, so its tests run on
//! any computer.

#![no_std]
#![forbid(unsafe_code)]

pub mod archive;
pub mod content;
mod homes;
mod locks;
pub mod mount;
pub mod server;
pub mod settings;
pub mod tree;

#[cfg(test)]
extern crate std;
#[cfg(test)]
mod tests;
