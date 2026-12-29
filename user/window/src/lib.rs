//! For programs that open a window: its connection to the compositor, its frame,
//! and text, rectangles or pictures in it.

#![no_std]

mod connection;
mod frame;
mod window;

pub use window::{Input, Window};
