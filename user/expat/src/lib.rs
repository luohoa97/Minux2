//! Expat 2.11.0, which reads XML, for C programs. This crate only builds it. Its code is in
//! `source/`, unchanged, and `LICENSE` has its license.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
