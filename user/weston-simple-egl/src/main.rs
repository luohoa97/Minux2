//! `weston-simple-egl`, unchanged: a triangle that turns, drawn with OpenGL ES through Mesa.
//! It comes with Weston 16.0.2.
//!
//! Its `main` starts like that of any program in C, because Mesa needs a large stack.

#![no_std]
#![no_main]

use libwayland as _;
use mesa as _;
use minux_c as _;
