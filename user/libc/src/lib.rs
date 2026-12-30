//! The C library of Minux, with its headers in `include/`. [`files`] says which files
//! there are, and [`threads`] how a program can have more than one thread.
//!
//! Everything here works with the calling program's own capabilities.

#![no_std]
// Otherwise the compiler knows what C functions with these names do, and replaces
// calls to one with another. In here, that makes functions call themselves.
#![no_builtins]

extern crate alloc;

mod barriers;
mod bus;
pub mod compositor;
pub mod connections;
mod descriptors;
mod directories;
mod downloads;
mod drops;
mod events;
mod ffi;
pub mod files;
pub mod gpu;
mod heap;
pub mod internet;
mod jump;
mod lazy;
pub mod libraries;
mod lock;
mod login;
pub mod modules;
mod news;
mod paths;
mod picker;
mod pipes;
mod posix;
pub mod proc;
pub mod processes;
pub mod pty;
pub mod rights;
pub mod screen;
mod service;
mod shared;
mod signals;
mod sockets;
mod sound;
pub mod stack;
mod status;
mod stdio;
mod stdlib;
mod streams;
mod string;
mod system;
pub mod terminal;
pub mod text;
pub mod threads;
mod tls;
pub mod vfork;
mod volume;
mod wants;

pub use downloads::Identity;

use abi::Error;

/// Where text for file 1 and 2 goes.
pub type Output = fn(&[u8]);

/// Sets everything up, with the environment variables and directories that this
/// program was started with. Needs the program's own address space, and untyped memory
/// for the heap and thread-local variables.
///
/// # Safety
/// Call this once, before any C function, and from the program's only thread.
pub unsafe fn init(space: u64, memory: u64, output: Output) -> Result<(), Error> {
    // SAFETY: passed on to the caller.
    unsafe {
        init_without_constructors(space, memory, output)?;
        run_constructors();
    }
    Ok(())
}

/// Like [`init`], for a program whose `main` gets a thread of its own. That thread must
/// call [`run_constructors`]: C++ expects its constructors to run on the thread of `main`.
///
/// # Safety
/// The same as for [`init`].
pub unsafe fn init_without_constructors(
    space: u64,
    memory: u64,
    output: Output,
) -> Result<(), Error> {
    // SAFETY: passed on to the caller.
    unsafe {
        heap::init(space, memory)?;
        proc::note_start();
        posix::set_output(output);
        posix::set_environment();
        posix::set_program_name();
        tls::init()?;
    }
    descriptors::init()?;
    files::mount_given().map_err(|_| Error::Disconnected)
}

/// Calls what has to run before `main`.
///
/// # Safety
/// Call this once, after [`init_without_constructors`].
pub unsafe fn run_constructors() {
    let run = |start: *const extern "C" fn(), end: *const extern "C" fn()| {
        let count = (end as usize - start as usize) / size_of::<extern "C" fn()>();
        // SAFETY: the linker put pointers to functions there. The program is ready for them.
        for function in unsafe { core::slice::from_raw_parts(start, count) } {
            function();
        }
    };
    let middle = &raw const __init_array_libraries;
    // The program has the C++ library in it, which its shared libraries use already.
    run(&raw const __init_array_start, middle);
    libraries::run_constructors();
    run(middle, &raw const __init_array_end);
}

unsafe extern "C" {
    // From `user.ld`: the functions that C code marks with `constructor`.
    static __init_array_start: extern "C" fn();
    static __init_array_libraries: extern "C" fn();
    static __init_array_end: extern "C" fn();
}

/// Mutable state that all threads share.
struct Local<T>(core::cell::UnsafeCell<T>);

// SAFETY: only the thread that holds the lock uses it.
unsafe impl<T> Sync for Local<T> {}

/// Rust code in here gets its memory from `malloc`, too. If there is none left where
/// that can't be reported, the program ends.
struct Heap;

#[global_allocator]
static HEAP: Heap = Heap;

// SAFETY: that's what these functions do.
unsafe impl core::alloc::GlobalAlloc for Heap {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        heap::allocate(layout.size(), layout.align())
    }

    unsafe fn dealloc(&self, block: *mut u8, _: core::alloc::Layout) {
        // SAFETY: passed on to the caller.
        unsafe { heap::free(block) }
    }
}

impl<T> Local<T> {
    const fn new(value: T) -> Self {
        Self(core::cell::UnsafeCell::new(value))
    }

    /// Runs `f` on the value. `f` must not use the same value again.
    fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let _lock = lock::hold();
        // SAFETY: only this thread has the lock, and no caller nests this.
        f(unsafe { &mut *self.0.get() })
    }
}
