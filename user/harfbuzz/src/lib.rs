//! HarfBuzz 12.3.2, which picks and places the letters of a font for a text, for C programs.
//! This crate only builds it. Its code is in `source/`, unchanged, and `LICENSE` has its
//! license.

#![no_std]

// So that their functions are there when a program links this.
use freetype as _;
use minux_libc as _;
