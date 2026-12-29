//! NetSurf 3.11, a web browser. Its code is in `source/`, unchanged, and `import.sh`
//! brings a newer version. Its window is `glue/window.c`.
//!
//! `netsurf.needs` says what it gets from the shell. Unlike other programs, that includes
//! every public computer on the internet.

#![no_std]
#![no_main]

extern crate alloc;

use abi::Error;
use alloc::{ffi::CString, format, vec::Vec};
use cairo as _;
use core::{
    ffi::{CStr, c_char, c_int},
    sync::atomic::{AtomicPtr, Ordering},
};
use curl as _;
use freetype as _;
use libjpeg as _;
use libpng as _;
use libwayland as _;
use minux_libc::{compositor::use_compositor, files, internet::use_network};
use pixman as _;
use rt::{
    Endpoint,
    shell::{COMPOSITOR, MEMORY, NETWORK, SPACE},
    start::{self, capability},
};
use zlib as _;

rt::entry!(run);

/// Then come more of NetSurf's options, and only after them the rest.
const FIRST: [&CStr; 2] = [
    c"netsurf",
    c"--ca_bundle=/usr/share/certificates/mozilla.pem",
];

/// What a system trusts besides those.
const CERTIFICATES: &str = "/etc/certificates";

/// These pick the window in `glue/window.c`, and its size. What the user types follows.
const WINDOW: [&CStr; 6] = [c"-f", c"window", c"-w", c"800", c"-h", c"600"];

/// Where `glue/download.c` keeps what arrives before the user picked a file. It takes the
/// name away at once, so nobody else sees that.
#[unsafe(export_name = "netsurf_early_path")]
static EARLY_PATH: AtomicPtr<c_char> = AtomicPtr::new(core::ptr::null_mut());

/// `O_WRONLY`, `O_CREAT` and `O_TRUNC`.
const WRITE: c_int = 1;
const CREATE: c_int = 0o100;
const EMPTY: c_int = 0o1000;

const MAX_ARGUMENTS: usize = 32;

/// The linker only takes files from a C library that something refers to. These announce
/// themselves to libnsfb, so nothing else does: the window, and pictures in memory.
#[used]
// SAFETY: only for their addresses.
static SURFACES: [&Opaque; 2] = unsafe { [&window_rtns, &ram_rtns] };

#[repr(C)]
struct Opaque(u8);

unsafe extern "C" {
    static window_rtns: Opaque;
    static ram_rtns: Opaque;
    fn main(count: c_int, arguments: *mut *mut c_char) -> c_int;
    fn exit(code: c_int) -> !;
    fn open(path: *const c_char, how: c_int, mode: c_int) -> c_int;
    fn dup2(file: c_int, number: c_int) -> c_int;
    fn close(file: c_int) -> c_int;
    fn rename(from: *const c_char, to: *const c_char) -> c_int;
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
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(capability(SPACE)?, capability(MEMORY)?, |_| {}) }?;
    use_compositor(Endpoint(capability(COMPOSITOR)?));
    // libwayland insists, but the connection leads to the compositor whatever this says.
    // SAFETY: these are C strings.
    unsafe { setenv(c"XDG_RUNTIME_DIR".as_ptr(), c"/run".as_ptr(), 1) };
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }
    for (path, contents) in weston_toolkit::FILES {
        files::add(path, contents).map_err(|_| Error::OutOfMemory)?;
    }
    // Fontconfig wants to keep what it finds about the fonts. This is only in memory.
    let _ = files::add("/var/cache/fontconfig/CACHEDIR.TAG", b"");
    xkbcommon::add_layouts().map_err(|_| Error::OutOfMemory)?;

    let mut more = Vec::new();
    for (name, _) in start::page().capabilities() {
        if name == CERTIFICATES {
            more.push(format!("--ca_path={name}"));
        } else if name.ends_with("/.netsurf") {
            log(name);
            let early = CString::new(format!("{name}/download")).map_err(|_| Error::BadArgument)?;
            EARLY_PATH.store(early.into_raw(), Ordering::Relaxed);
            more.push(format!("--cookie_file={name}/Cookies"));
            more.push(format!("--cookie_jar={name}/Cookies"));
        }
    }
    let more: Vec<_> = more.into_iter().flat_map(CString::new).collect();
    let more = more.iter().map(|option| option.as_c_str());

    // The one after the last must stay null.
    let mut arguments = [core::ptr::null_mut(); MAX_ARGUMENTS + 1];
    let mut count = 0;
    let given = start::page().arguments().skip(1);
    for argument in FIRST.into_iter().chain(more).chain(WINDOW).chain(given) {
        let place = arguments[..MAX_ARGUMENTS].get_mut(count);
        // NetSurf changes the list. SAFETY: it's a C string.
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

/// Puts what NetSurf prints into a file, because nobody sees it otherwise. It only has
/// what the last run printed, and `log.old` what the one before did.
fn log(directory: &str) {
    let path = CString::new(format!("{directory}/log"));
    let old = CString::new(format!("{directory}/log.old"));
    let (Ok(path), Ok(old)) = (path, old) else {
        return;
    };
    // SAFETY: these are C strings, and nothing uses the numbers yet.
    unsafe {
        rename(path.as_ptr(), old.as_ptr());
        let file = open(path.as_ptr(), WRITE | CREATE | EMPTY, 0o644);
        if file >= 0 {
            dup2(file, 1);
            dup2(file, 2);
            close(file);
        }
    }
}
