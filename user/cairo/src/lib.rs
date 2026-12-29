//! Cairo 1.18.4, which draws lines, shapes and text, for C programs. This crate only
//! builds it, and only for pictures in memory and PNG files. Its code is in `source/`, unchanged,
//! without the parts for other systems. `COPYING` has its license.
//!
//! Fontconfig picks the fonts. A program that was handed none gets the one that Cairo
//! brings along.

#![no_std]

// So that their functions are there when a program links this.
use fontconfig as _;
use freetype as _;
use libpng as _;
use minux_libc as _;
use pixman as _;
