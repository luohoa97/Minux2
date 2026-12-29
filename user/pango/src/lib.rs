//! Pango 1.58.3, which lays out text in any language, for C programs. Its code is in `source/`,
//! unchanged, and `COPYING` has its license. `src/jobs.c` lets it work without threads. Only
//! the scanner for emoji is our own, see `src/included/`.

#![no_std]

// So that their functions are there when a program links this.
use {
    cairo as _, fontconfig as _, freetype as _, fribidi as _, glib as _, harfbuzz as _,
    minux_libc as _,
};
