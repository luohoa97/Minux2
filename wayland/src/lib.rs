//! The Wayland protocol: the message format in [`wire`], and the numbers in
//! [`protocol`]. Compositors and clients both use it, and nothing here is
//! specific to one of them or to Minux.
//! <https://gitlab.freedesktop.org/wayland/wayland/-/blob/main/protocol/wayland.xml>

#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod protocol;
pub mod wire;
