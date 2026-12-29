//! Cairo 1.18.4, which draws lines, shapes and text, for C programs. This crate only
//! builds it, and only for pictures in memory and PNG files. Its code is in `source/`, unchanged,
//! without the parts for other systems. `COPYING` has its license.
//!
//! There is no FreeType yet, so all text is in the font that Cairo brings along.

#![no_std]

// So that their functions are there when a program links this.
use libc_shim as _;
use libpng as _;
use pixman as _;
