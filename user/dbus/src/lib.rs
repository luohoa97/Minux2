//! libdbus 1.16.4, with which C programs and Qt talk over the bus in `user/bus`. This crate
//! only builds it. Its code is in `source/`, unchanged, and `LICENSE` has its license.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
