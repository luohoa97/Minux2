//! Mbed TLS 4.1.1, for encrypted connections, with a small part of the interface of
//! libtls (`include/tls.h`) on top. This crate only builds them. The code of Mbed TLS is
//! in `source/`, unchanged. It can be used under the Apache License 2.0 or the GPL, version
//! 2 or later. `config/` says which parts there are, and `import.sh` brings a newer
//! version.
//!
//! It gives a program no permissions: the program still needs the network, and must be
//! able to read the certificates to trust.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
