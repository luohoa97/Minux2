//! Starts programs for panels and menus, as often as someone asks. So programs need no place in
//! init's service list, and whoever has a button for one doesn't need its rights.
//!
//! Init hands this program what programs may need, as it does for a shell. A program gets the part
//! that its file of needs in `/usr/share/needs` asks for. Those who ask can only say a
//! name: no arguments, and no program without a window.
//!
//! All programs end with the launcher, and that ends with the compositor.

#![no_std]
#![no_main]

use abi::Error;
use core::ffi::c_char;
use minux_libc::{files::keep_none, internet::use_network, processes};
use rt::{
    Endpoint, Event, Log, Message, Notification,
    launcher::{Answer, Asked},
    names::look_up,
    reply,
    service::{self, CALLS, EXTRAS},
    shell::{ENDPOINT, MEMORY, NETWORK, SPACE},
    start::capability,
};

rt::entry!(main);

unsafe extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
    fn mkdir(path: *const c_char, mode: u32) -> i32;
}

/// What init's service list grants first. It finds the rest by name.
const LOG: Log = Log(EXTRAS);
/// Asks init for another terminal, and can't do anything else. A shell needs more than
/// this program has, so init starts those. Weston's panel asks init itself, so there this
/// fails.
const TERMINAL: Notification = Notification(EXTRAS + 1);

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => {
            let _ = LOG.line(format_args!("launcher: can't go on: {error:?}"));
            1
        }
    }
}

fn run() -> Result<(), Error> {
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(capability(SPACE)?, capability(MEMORY)?, |_| {}) }?;
    let compositor = look_up("compositor").map_err(|_| Error::BadArgument)?;
    processes::share_compositor(compositor);
    // For those that show others, such as the settings.
    processes::share_launcher(Endpoint(capability(ENDPOINT)?));
    keep_none();
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }
    // SAFETY: both are C strings. A program can't save anything without this directory, but
    // it can say that best itself.
    unsafe {
        let home = getenv(c"HOME".as_ptr());
        if !home.is_null() {
            mkdir(home, 0o755);
        }
    }
    let ended = processes::ended()?;
    service::ready()?;
    loop {
        match CALLS.recv_or_wait(false, ended, None)? {
            Event::Call(request) => {
                let answer = open(request.message);
                // Someone who is gone by now needs no answer.
                let _ = reply(Message {
                    label: answer as u64,
                    ..Message::default()
                });
            }
            _ => processes::forget_ended(|name, how| {
                let _ = match how {
                    0 => LOG.line(format_args!("launcher: {name} ended")),
                    _ => LOG.line(format_args!("launcher: {name} ended with {how:#x}")),
                };
            }),
        }
    }
}

fn open(message: Message) -> Answer {
    let asked = Asked::new(message);
    let Some(name) = asked.as_ref().and_then(Asked::name) else {
        return Answer::Unknown;
    };
    if name == "weston-terminal" {
        return match TERMINAL.notify() {
            Ok(()) => Answer::Started,
            Err(_) => Answer::Failed,
        };
    }
    match processes::start_program(name) {
        Ok(()) => {
            let _ = LOG.line(format_args!("launcher: started {name}"));
            Answer::Started
        }
        Err(processes::NotStarted::Unknown) => {
            let _ = LOG.line(format_args!("launcher: there is no program {name}"));
            Answer::Unknown
        }
        Err(processes::NotStarted::Failed(error)) => {
            let _ = LOG.line(format_args!("launcher: {name} can't start: error {error}"));
            Answer::Failed
        }
    }
}
