//! Toybox: `ls`, `cat`, `grep` and many more commands in one program. The first
//! argument says which one to run. The commands are C code in `source/`, unchanged, and
//! `import.sh` brings a newer version.
//!
//! A command can only reach the directories that it was handed, see
//! [`libc_shim::files`]. The same goes for other computers.

#![no_std]
#![no_main]

use abi::{Error, kind};
use core::ffi::{c_char, c_int};
use libc_shim::{files::keep_none, internet::use_network, terminal::use_terminal};
use mbedtls as _;
use rt::{
    Endpoint, Notification,
    object::make,
    shell::{CONSOLE, MEMORY, NETWORK, SPACE},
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
    unsafe { libc_shim::init(capability(SPACE)?, memory, |_| {}) }?;
    let events = Notification(make(memory, kind::NOTIFICATION)?);
    use_terminal(Endpoint(capability(CONSOLE)?), events)?;
    keep_none();
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }

    // The one after the last must stay null.
    let mut arguments = [core::ptr::null_mut(); MAX_ARGUMENTS + 1];
    let mut count = 0;
    for argument in start::page().arguments() {
        let place = arguments[..MAX_ARGUMENTS].get_mut(count);
        // Toybox changes some of them. SAFETY: it's a C string.
        *place.ok_or(Error::TooLong)? = unsafe { strdup(argument.as_ptr()) };
        count += 1;
    }
    // SAFETY: that's a list of C strings, up to a null pointer, and all of it stays
    // until the program ends.
    unsafe {
        let code = main(count as c_int, arguments.as_mut_ptr());
        exit(code)
    }
}
