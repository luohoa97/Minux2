//! The C functions that Blood's runtime calls, on top of Minux.
//!
//! This isn't a whole libc. It has what Blood 0.0.26 links to, for programs with
//! one thread. There are no files, environment variables or signals, so asking
//! for one fails the way it would on Linux.
//!
//! Everything here works with the calling program's own capabilities.

#![no_std]

mod format;
mod heap;
mod jump;
mod posix;
mod tls;

use abi::Error;

/// Where text for file 1 and 2 goes.
pub type Output = fn(&[u8]);

/// Sets everything up. Needs the program's own address space, and untyped memory
/// for the heap and thread-local variables.
///
/// # Safety
/// Call this once, before any C function, and from the program's only thread.
pub unsafe fn init(space: u64, memory: u64, output: Output) -> Result<(), Error> {
    // SAFETY: passed on to the caller.
    unsafe {
        heap::init(space, memory);
        posix::set_output(output);
        tls::init()
    }
}

/// Mutable state of a program that has only one thread.
struct Local<T>(core::cell::UnsafeCell<T>);

// SAFETY: `init` requires that there is only one thread.
unsafe impl<T> Sync for Local<T> {}

impl<T> Local<T> {
    const fn new(value: T) -> Self {
        Self(core::cell::UnsafeCell::new(value))
    }

    /// Runs `f` on the value. `f` must not use the same value again.
    fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        // SAFETY: there is one thread, and no caller nests this.
        f(unsafe { &mut *self.0.get() })
    }
}
