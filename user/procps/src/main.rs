//! `ps`, `top`, `pgrep`, `pkill`, `free` and `uptime` from procps-ng 4.0.8, in one program. The
//! first argument says which one to run. The commands are C code in `source/`, unchanged,
//! `generated/` has what its own script finds out about Minux, and `import.sh` brings a newer
//! version.
//!
//! They look at `/proc`, which nothing else on Minux has. This one is only for the program
//! that reads it, and shows what the shell started that this came from, see
//! [`minux_libc::proc`]. Only `pkill` can end any of that.

#![no_std]
#![no_main]

use abi::Error;
use core::ffi::{c_char, c_int};
use minux_libc::{files::keep_none, proc, terminal::use_terminal};
use ncurses as _;
use rt::{
    Endpoint,
    shell::{CONSOLE, MEMORY, SPACE},
    start::{self, capability},
};

rt::entry!(run);

const MAX_ARGUMENTS: usize = 128;

type Main = unsafe extern "C" fn(c_int, *mut *mut c_char) -> c_int;

unsafe extern "C" {
    fn free_main(count: c_int, arguments: *mut *mut c_char) -> c_int;
    fn pgrep_main(count: c_int, arguments: *mut *mut c_char) -> c_int;
    fn ps_main(count: c_int, arguments: *mut *mut c_char) -> c_int;
    fn top_main(count: c_int, arguments: *mut *mut c_char) -> c_int;
    fn uptime_main(count: c_int, arguments: *mut *mut c_char) -> c_int;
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
    proc::show()?;

    // The one after the last must stay null.
    let mut arguments = [core::ptr::null_mut(); MAX_ARGUMENTS + 1];
    let mut count = 0;
    let mut main: Option<Main> = None;
    for argument in start::page().arguments() {
        if count == 0 {
            let name = argument.to_bytes().rsplit(|byte| *byte == b'/').next();
            main = match name.unwrap_or_default() {
                b"free" => Some(free_main),
                b"pgrep" | b"pkill" => Some(pgrep_main),
                b"ps" => Some(ps_main),
                b"top" => Some(top_main),
                b"uptime" => Some(uptime_main),
                _ => None,
            };
        }
        let place = arguments[..MAX_ARGUMENTS].get_mut(count);
        // SAFETY: it's a C string.
        *place.ok_or(Error::TooLong)? = unsafe { strdup(argument.as_ptr()) };
        count += 1;
    }
    let main = main.ok_or(Error::BadArgument)?;
    // SAFETY: that's a list of C strings, up to a null pointer, and all of it stays until
    // the program ends.
    unsafe {
        let code = main(count as c_int, arguments.as_mut_ptr());
        exit(code)
    }
}
