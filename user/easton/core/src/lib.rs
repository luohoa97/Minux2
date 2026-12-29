//! What Easton, the compositor, knows about windows, input and drawing. It
//! leaves the screen, the memory and the transport to its [`server::Host`], so
//! it can be tested anywhere.

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod cursor;
mod geometry;
mod list;
pub mod server;
