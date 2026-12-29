//! GLib 2.90.3 with GObject, which programs in C use for lists, texts and objects. This
//! crate only builds it. Its code is in `source/`, unchanged, without the parts for other
//! systems. `COPYING` has its license.
//!
//! Of GIO there are only the headers and what Pango needs. There are no regular
//! expressions.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
