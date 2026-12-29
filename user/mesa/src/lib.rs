//! Mesa 26.2.8, which draws with OpenGL ES 2 to 3.2, for C programs: EGL, GLESv2 and GBM.
//! Its only driver is virgl, for the graphics card of a virtual machine, which passes all of
//! it on to the computer around it. Without such a card, `eglInitialize` fails, and programs
//! draw on the CPU.
//!
//! This crate only builds it. Its code is in `source/`, unchanged, and `import.py` says how
//! that and `generated.tar.xz` get there.

#![no_std]

// So that their functions are there when a program links this.
use libdrm as _;
use libwayland as _;
use minux_libc as _;
