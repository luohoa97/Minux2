//! For programs that people look at and type into. A [`Terminal`] is either a
//! window or the whole screen, and a program doesn't have to care which.

#![no_std]

mod connection;
mod frame;
mod terminal;
mod window;

pub use terminal::{Options, Terminal};
pub use window::{Input, Window};
