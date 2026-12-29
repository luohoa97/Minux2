//! FriBidi 1.0.16, which finds out how to order text that goes from right to left, for C
//! programs. This crate only builds it. Its code is in `source/`, unchanged, and `COPYING`
//! has its license.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
