//! nano 9.4, the editor. All its code is in `source/`, unchanged, `generated/` has what its own
//! scripts find out about Minux, and `import.sh` brings a newer version.
//!
//! It only reaches the files in its arguments, its settings and its colors for languages. For
//! any other file, the user is asked with the file picker, see `glue/picker.c`.

#![no_std]
#![no_main]

use abi::Error;
use core::ffi::{c_char, c_int};
use minux_libc::{files::keep_none, terminal::use_terminal};
use ncurses as _;
use rt::{
    Endpoint,
    shell::{CONSOLE, MEMORY, SPACE},
    start::{self, capability},
};

rt::entry!(run);

const MAX_ARGUMENTS: usize = 128;

unsafe extern "C" {
    fn main(count: c_int, arguments: *mut *mut c_char) -> c_int;
    fn exit(code: c_int) -> !;
    fn strdup(text: *const c_char) -> *mut c_char;
}

fn run(_: usize) -> u64 {
    match start() {
        Ok(code) => code,
        Err(error) => error as u64,
    }
}

fn start() -> Result<u64, Error> {
    let memory = capability(MEMORY)?;
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(capability(SPACE)?, memory, |_| {}) }?;
    // Its files can all lead somewhere else.
    if let Ok(console) = capability(CONSOLE) {
        use_terminal(Endpoint(console))?;
    }
    keep_none();

    // The one after the last must stay null.
    let mut arguments = [core::ptr::null_mut(); MAX_ARGUMENTS + 1];
    let mut count = 0;
    for argument in start::page().arguments() {
        let place = arguments[..MAX_ARGUMENTS].get_mut(count);
        // SAFETY: it's a C string.
        *place.ok_or(Error::TooLong)? = unsafe { strdup(argument.as_ptr()) };
        count += 1;
    }
    // SAFETY: that's a list of C strings, up to a null pointer, and all of it stays until
    // the program ends.
    unsafe {
        let code = main(count as c_int, arguments.as_mut_ptr());
        exit(code)
    }
}
