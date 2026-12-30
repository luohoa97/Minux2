//! What a question about a downloaded program says, and how the answers are kept, without a
//! window or files.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod action;
mod program;
mod question;
mod record;
#[cfg(test)]
mod tests;
pub mod window;

pub use action::question_about;
pub use program::{Program, parse};
pub use question::question;
pub use record::{Record, list};
