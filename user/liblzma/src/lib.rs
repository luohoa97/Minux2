//! liblzma 5.8.5 from XZ Utils, which reads and writes `.xz` files. This crate only builds it.
//! Its code is in `source/`, unchanged, and `import.sh` brings a newer version.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
