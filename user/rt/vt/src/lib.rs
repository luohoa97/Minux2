//! The language that programs and terminals speak, which goes back to the DEC
//! VT100: text with escape codes one way, and keys as bytes the other way.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

mod keys;
mod parser;
mod screen;
#[cfg(test)]
mod tests;

pub use keys::{Decoder, Encoded, Key};
pub use screen::{BACKGROUND, Cell, Grid, Screen, TEXT};
