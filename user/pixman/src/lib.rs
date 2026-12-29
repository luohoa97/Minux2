//! Pixman 0.46.4, which draws pictures onto each other, for C programs. This
//! crate only builds it. Its code is in `source/`, unchanged, without the parts for
//! other CPUs. `COPYING` has its license.

#![no_std]

// So that its functions are there when a program links this.
use minux_libc as _;
