//! What a question about a downloaded program says, and how the answers are kept, without a
//! window or files.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod question;
mod record;
#[cfg(test)]
mod tests;

pub use question::Question;
pub use record::{Record, list};
