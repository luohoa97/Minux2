//! libwayland 1.26.0 for C programs: the server half for compositors, and the client
//! half for programs with windows. This crate only builds it. Its code is in
//! `source/`, unchanged. `LICENSE` has its license. `client.c` adds one thing around the client
//! half: who drops a file on a window hands it to the program there.
//!
//! Easton and the Rust programs don't need it. They have the `wayland` crate, which
//! speaks the same protocol.
//!
//! `config/generated/` has what its own build scripts would make. That's the version,
//! and what `wayland-scanner`, also from 1.26.0, makes from
//! `source/protocol/wayland.xml`, so that building Minux doesn't need that tool and
//! its XML parser. The files come from `server-header`, `client-header`, both again
//! with `-c`, and `public-code`, always with `-s`.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
