//! wlroots 0.20.2, which many compositors for Wayland are made with, for C programs. Its
//! code is in `source/`, unchanged, without the parts for Vulkan, Linux and X11.
//! `LICENSE` has its license.
//!
//! `backend.c` gives it the screen, the keyboard and the mouse. A program first calls
//! [`minux_libc::screen::open`], and [`minux_libc::connections::allow`] for the input driver. If it was
//! handed the graphics card, and that has 3D commands, the card draws. Mesa then needs a stack
//! of [`STACK`] bytes, see [`minux_libc::stack::run`].
//!
//! `config/generated/` has what `wayland-scanner` 1.26.0 makes from the protocols of
//! wlroots and of wayland-protocols 1.50, with `server-header` and `private-code`, and
//! `enum-header` for `wayland-protocols/`. `config/generated/gles2/` has what `embed.sh`
//! makes from the shaders. `other/` has headers for the few names that wlroots uses from Linux.

#![no_std]

use libdrm as _;
use libwayland as _;
use mesa as _;
use pixman as _;
use xkbcommon as _;

/// What Mesa needs to translate shaders.
pub const STACK: usize = 4 << 20;
