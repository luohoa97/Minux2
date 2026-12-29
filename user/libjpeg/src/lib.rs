//! libjpeg-turbo 3.2.2, which reads and writes JPEG pictures, for C programs. This crate
//! only builds it. Its code is in `source/`, unchanged, and `source/README.ijg` has its
//! license.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
