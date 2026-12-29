//! libxkbcommon 1.13.1, which knows keyboard layouts, for C programs. This crate only
//! builds it. Its code is in `source/`, unchanged, without the parts for X11.
//! `LICENSE` has its license.
//!
//! `config/` has what its own build scripts would make. That includes the parser,
//! which Bison 3.8.2 made from `source/src/xkbcomp/parser.y`, so that building Minux
//! doesn't need Bison.

#![no_std]

use minux_libc::files::{self, Failure};

/// Keyboard layouts, as names and contents. `data/README.md` says where they are from.
const LAYOUTS: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/layouts.rs"));

/// Puts the layouts where the library looks for them. They are only in the memory of
/// this program.
pub fn add_layouts() -> Result<(), Failure> {
    for (name, data) in LAYOUTS {
        let mut path = [0; 64];
        let parts = ["/usr/share/xkb/", name];
        let mut length = 0;
        for part in parts {
            path[length..length + part.len()].copy_from_slice(part.as_bytes());
            length += part.len();
        }
        files::add(str::from_utf8(&path[..length]).unwrap_or(name), data)?;
    }
    Ok(())
}
