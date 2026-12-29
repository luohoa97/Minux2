//! FreeType 2.15.0, which reads fonts and draws their letters, for C programs. This crate
//! only builds it. Its code is in `source/`, unchanged, and `LICENSE` has its licenses.

#![no_std]

// So that their functions are there when a program links this.
use libc_shim as _;
use libpng as _;
use zlib as _;
