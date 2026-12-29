//! libcurl 8.24.0, which gets web pages. This crate only builds it. Its code is in
//! `source/`, unchanged. `config/` says which parts there are: HTTP and HTTPS, and not the
//! 20 or so other protocols. `import.sh` brings a newer version.
//!
//! It gives a program no permissions: the program still needs the network, and must be
//! able to read the certificates to trust.

#![no_std]

// So that their functions are there when a program links this.
use mbedtls as _;
use minux_libc as _;
use zlib as _;
