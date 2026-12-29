//! libxml2 2.15.4, which reads and writes XML, for C programs. This crate only builds the
//! parser and the tree. Its code is in `source/`, unchanged, and `COPYING` has its license.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
