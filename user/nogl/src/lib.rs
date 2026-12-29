//! OpenGL ES and EGL without any graphics card behind them, for programs that can't be built
//! without. `eglGetDisplay` finds nothing, so they draw in memory instead. The headers in
//! `source/` are Khronos's, from libglvnd 1.7.0, unchanged. Mesa takes this crate's place one
//! day.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
