//! ncurses 6.6, which programs use to draw on a whole terminal. This crate only builds it.
//! Its code is in `source/`, unchanged, `generated/` has what its own scripts make for
//! Minux, and `import.sh` brings a newer version.
//!
//! The terminals that it knows are built in, because Minux has no files for them.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
