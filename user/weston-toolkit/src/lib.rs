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

/// A file of the theme that programs use if they don't choose one.
macro_rules! cursor {
    ($name:literal) => {
        (
            concat!("/usr/share/icons/default/cursors/", $name),
            include_bytes!(concat!("../cursors/", $name)),
        )
    };
}

/// Files that the toolkit reads, for the frames of windows and for the mouse pointer.
/// Programs add them to their memory.
///
/// The pointers are a theme in the format of Xcursor. The arrow is the one that Easton
/// has, and the others are those that libwayland-cursor has built in.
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
    cursor!("bottom_left_corner"),
    cursor!("bottom_right_corner"),
    cursor!("bottom_side"),
    cursor!("grabbing"),
    cursor!("hand1"),
    cursor!("left_ptr"),
    cursor!("left_side"),
    cursor!("right_side"),
    cursor!("top_left_corner"),
    cursor!("top_right_corner"),
    cursor!("top_side"),
    cursor!("watch"),
    cursor!("xterm"),
];
