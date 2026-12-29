//! libxkbcommon 1.13.1, which knows keyboard layouts, for C programs. This crate only
//! builds it. Its code is in `source/`, unchanged, without the parts for X11.
//! `LICENSE` has its license.
//!
//! `config/` has what its own build scripts would make. That includes the parser,
//! which Bison 3.8.2 made from `source/src/xkbcomp/parser.y`, so that building Minux
//! doesn't need Bison.

#![no_std]

// So that its functions are there when a program links this.
use libc_shim as _;
