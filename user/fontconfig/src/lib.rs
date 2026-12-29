//! Fontconfig 2.17.1, which finds the font for a name such as "monospace", for C programs.
//! This crate only builds it. Its code is in `source/`, unchanged, and `LICENSE` has its
//! license. `config/` has what its `meson.build` makes, with one set of answers for Minux.
//!
//! A program needs `/usr/share/fonts` and `/etc/fonts`, both only to read. It finds out
//! about the fonts each time it starts, which takes a few milliseconds, because it can't
//! keep that anywhere.

#![no_std]

// So that their functions are there when a program links this.
use expat as _;
use freetype as _;
use minux_libc::files;
use rt::Endpoint;

/// Lets C code find the fonts in these directories, with these settings. Without them,
/// Cairo only has the font that it brings along, so a program can go on.
pub fn use_fonts(fonts: Endpoint, settings: Endpoint) {
    let _ = files::mount("/usr/share/fonts", fonts);
    let _ = files::mount("/etc/fonts", settings);
    // It wants to keep what it finds, and complains if it has no place for that. This one
    // is only in the program's own memory.
    let _ = files::add("/var/cache/fontconfig/CACHEDIR.TAG", b"");
}
