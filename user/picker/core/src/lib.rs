//! What the picker does with names and directories, without a window or files.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod desktop;
mod dialog;
mod entry;
mod names;
#[cfg(test)]
mod tests;

pub use dialog::{Dialog, Item};
pub use entry::Entry;
pub use names::{MAX_NAME, check, clean, directory_of};
