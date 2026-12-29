//! What Weston's own programs share: a small toolkit for windows. Weston 16.0.2 has its
//! code, which is in `user/weston/source/`, unchanged. This crate only builds it.
//!
//! `config/generated/` has what `wayland-scanner` 1.26.0 makes from the protocols of
//! Weston and of wayland-protocols 1.47, with `client-header`.

#![no_std]

// So that their functions are there when a program links this.
use cairo as _;
use libpng as _;
use libwayland as _;
use pixman as _;
use xkbcommon as _;

/// The files in `/usr/share/weston` that the toolkit reads for the frames of windows.
/// Programs add them to their memory.
pub const FILES: &[(&str, &[u8])] = &[
    (
        "/usr/share/weston/icon_window.png",
        include_bytes!("../../weston/source/data/icon_window.png"),
    ),
    (
        "/usr/share/weston/sign_close.png",
        include_bytes!("../../weston/source/data/sign_close.png"),
    ),
    (
        "/usr/share/weston/sign_maximize.png",
        include_bytes!("../../weston/source/data/sign_maximize.png"),
    ),
    (
        "/usr/share/weston/sign_minimize.png",
        include_bytes!("../../weston/source/data/sign_minimize.png"),
    ),
];
