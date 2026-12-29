//! Asks whether to log out, and does it. It's behind a button of the desktop. `logout` in a
//! terminal doesn't ask.

#![no_std]
#![no_main]

use abi::Error;
use cairo as _;
use libwayland as _;
use minux_libc::{compositor::use_compositor, files};
use pixman as _;
use rt::{
    Endpoint,
    accounts::{Accounts, Answer},
    shell::{ACCOUNTS, COMPOSITOR, MEMORY, SPACE},
    start::capability,
};

rt::entry!(main);

unsafe extern "C" {
    /// Returns whether the user said yes.
    fn leave_ask() -> bool;
}

fn main(_: usize) -> u64 {
    run().map_or_else(|error| error as u64, |()| 0)
}

fn run() -> Result<(), Error> {
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(capability(SPACE)?, capability(MEMORY)?, |_| {}) }?;
    use_compositor(Endpoint(capability(COMPOSITOR)?));
    for (path, contents) in weston_toolkit::FILES {
        files::add(path, contents).map_err(|_| Error::OutOfMemory)?;
    }
    // Fontconfig wants to keep what it finds about the fonts. This is only in memory.
    let _ = files::add("/var/cache/fontconfig/CACHEDIR.TAG", b"");
    xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;
    let accounts = Accounts(Endpoint(capability(ACCOUNTS)?));
    // SAFETY: all that it needs is there, and this runs once.
    if unsafe { leave_ask() } && accounts.log_out()? != Answer::Done {
        return Err(Error::BadArgument);
    }
    Ok(())
}
