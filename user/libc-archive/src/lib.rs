//! The C library as a file that any compiler for x86-64 can link to: `libc.a`. `xtask`
//! makes it from this crate, and hides everything that C has no name for.
//!
//! It also has what runs before `main`. The program gets what it was handed when it was
//! started, and nothing else.

#![no_std]

use abi::Error;
use core::ffi::{c_char, c_int, c_void};
use minux_libc::{
    compositor::use_compositor, files::keep_none, internet::use_network, libraries,
    processes::share_compositor, rights, screen, terminal::use_terminal, threads,
};
use rt::{
    Endpoint, Log,
    names::look_up,
    service,
    shell::{COMPOSITOR, CONSOLE, ENDPOINT, LOG, MEMORY, NAMES, NETWORK, SCREEN, SPACE},
    start::{self, capability},
};

rt::entry!(run);

/// Half of what the first thread has on Linux, because all of it takes memory at once.
const STACK: usize = 4 << 20;

unsafe extern "C" {
    fn main(count: c_int, arguments: *mut *mut c_char, environment: *mut *mut c_char) -> c_int;
    fn exit(code: c_int) -> !;
    fn chdir(path: *const c_char) -> c_int;
    fn setenv(name: *const c_char, value: *const c_char, replace: c_int) -> c_int;
    fn getenv(name: *const c_char) -> *const c_char;
    fn mkdir(path: *const c_char, mode: u32) -> c_int;
    fn strdup(text: *const c_char) -> *mut c_char;
    fn calloc(count: usize, size: usize) -> *mut c_void;
    static environ: *mut *mut c_char;
}

fn run(argument: usize) -> u64 {
    match start(argument as u64) {
        Ok(error) | Err(error) => error as u64,
    }
}

fn start(argument: u64) -> Result<Error, Error> {
    let (space, memory) = (capability(SPACE)?, capability(MEMORY)?);
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init_without_constructors(space, memory, log) }?;
    let is_service = capability(NAMES).is_ok();
    let find = |role, own| match is_service {
        true => look_up(role).ok(),
        false => capability(own).ok().map(Endpoint),
    };
    if let Some(console) = find("console", CONSOLE) {
        use_terminal(console)?;
    }
    if let Some(compositor) = find("compositor", COMPOSITOR) {
        share_compositor(compositor);
        use_compositor(compositor);
        // Programs look for its socket there, but any address leads to the compositor.
        // SAFETY: these are C strings.
        unsafe { setenv(c"XDG_RUNTIME_DIR".as_ptr(), c"/run".as_ptr(), 0) };
    }
    if let Ok(driver) = capability(SCREEN) {
        // Then it's a compositor, and others connect to it.
        screen::open(Endpoint(driver), space, memory)?;
        rights::allow(capability(ENDPOINT)?, argument)?;
    }
    keep_none();
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }
    // SAFETY: there is still only one thread.
    if unsafe { libraries::load() }.is_err() {
        // What a shell says about a program that can't start.
        rt::exit(127);
    }
    if is_service {
        go_home();
        service::ready()?;
    }
    Ok(threads::run(first_thread, core::ptr::null_mut(), STACK))
}

/// What goes to standard output and error, as long as no terminal or file is there. Only some
/// services may write to the log.
fn log(text: &[u8]) {
    let Ok(log) = capability(LOG).map(Log) else {
        return;
    };
    for piece in text.chunks(abi::MAX_LOG) {
        let _ = log.write(str::from_utf8(piece).unwrap_or("?"));
    }
}

/// Init only knows where the user's own directory should be.
fn go_home() {
    // SAFETY: these are C strings. Without the directory, the program starts at the top.
    unsafe {
        let home = getenv(c"HOME".as_ptr());
        if !home.is_null() {
            mkdir(home, 0o755);
            chdir(home);
        }
    }
}

extern "C" fn first_thread(_: *mut c_void) -> *mut c_void {
    // SAFETY: `start` left them for this thread, and nothing else runs yet.
    unsafe { minux_libc::run_constructors() };
    let count = start::page().arguments().count();
    // SAFETY: the list has room for all arguments and a null pointer, and stays until the
    // program ends. `main` is what the program has to bring.
    unsafe {
        let list: *mut *mut c_char = calloc(count + 1, size_of::<*mut c_char>()).cast();
        if list.is_null() {
            exit(127);
        }
        for (i, argument) in start::page().arguments().enumerate() {
            // Programs may change them.
            list.add(i).write(strdup(argument.as_ptr()));
        }
        exit(main(count as c_int, list, environ))
    }
}

// Rust and headers of other C libraries call it that. What it does is the same here.
core::arch::global_asm!(".globl __isoc99_sscanf", "__isoc99_sscanf: jmp sscanf");
