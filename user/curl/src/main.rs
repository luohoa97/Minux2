//! The `curl` command, which gets files from the web. It only reaches the computers in its
//! arguments, and the directories that `curl.needs` asks for.

#![no_std]
#![no_main]

use abi::Error;
use core::ffi::{c_char, c_int};
use curl as _;
use minux_libc::{files::keep_none, internet::use_network, terminal::use_terminal};
use rt::{
    Endpoint,
    shell::{CONSOLE, MEMORY, NETWORK, SPACE},
    start::{self, capability},
};

rt::entry!(run);

const MAX_ARGUMENTS: usize = 128;

/// What a system trusts besides the usual ones.
const CERTIFICATES: &str = "/etc/certificates";

unsafe extern "C" {
    fn curl_main(count: c_int, arguments: *mut *mut c_char) -> c_int;
    fn exit(code: c_int) -> !;
    fn setenv(name: *const c_char, value: *const c_char, replace: c_int) -> c_int;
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
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }

    // It knows the others by itself.
    if start::page()
        .capabilities()
        .any(|(name, _)| name == CERTIFICATES)
    {
        // SAFETY: these are C strings.
        unsafe { setenv(c"SSL_CERT_DIR".as_ptr(), c"/etc/certificates".as_ptr(), 0) };
    }

    // The one after the last must stay null.
    let mut arguments = [core::ptr::null_mut(); MAX_ARGUMENTS + 1];
    let mut count = 0;
    for argument in start::page().arguments() {
        let place = arguments[..MAX_ARGUMENTS].get_mut(count);
        // Curl hides some of them. SAFETY: it's a C string.
        *place.ok_or(Error::TooLong)? = unsafe { strdup(argument.as_ptr()) };
        count += 1;
    }
    // SAFETY: that's a list of C strings, up to a null pointer, and all of it stays until
    // the program ends.
    unsafe {
        let code = curl_main(count as c_int, arguments.as_mut_ptr());
        exit(code)
    }
}
