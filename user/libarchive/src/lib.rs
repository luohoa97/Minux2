//! libarchive 3.8.9, which reads and writes archives. This crate only builds it, and
//! `user/bsdtar` and `user/bsdunzip` are its commands. All their code is in `source/`,
//! unchanged. `config/` says what Minux has, and `import.sh` brings a newer version.

#![no_std]

// So that their functions are there when a program links this.
use liblzma as _;
use minux_libc as _;
use zlib as _;
