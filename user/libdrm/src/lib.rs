//! libdrm, which programs in C use to talk to a graphics card. On Linux, that's the kernel.
//! Here, the C library stands in for it, see `gpu.rs` there. What finds out which cards there
//! are is ours, in `devices.c`.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
