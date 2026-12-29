//! libpng 1.6.57, which reads and writes PNG pictures, for C programs. This crate only
//! builds it. Its code is in `source/`, unchanged, and `LICENSE` has its license.

#![no_std]

// So that their functions are there when a program links this.
use minux_libc as _;
use zlib as _;
