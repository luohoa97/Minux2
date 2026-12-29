//! A service that is written in Blood. This Rust half receives the calls, and
//! gives the Blood half a way to reach the display.

#![no_std]
#![no_main]

use core::{
    ffi::{CStr, c_char},
    slice,
};
use rt::{
    Endpoint, Message,
    greeter::{CRASH, GREET, MAX_SUM, OK, REFUSED, SUM},
    names::look_up,
    serial,
    service::{self, CALLS, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;

// SAFETY: these match the header that Blood generates for `blood/main.blood`.
unsafe extern "C" {
    fn greeter_greet(name: *const u8, length: usize, visit: u64) -> i32;
    safe fn greeter_sum(count: u64) -> u64;
    safe fn greeter_crash(index: u64) -> u32;
    /// Why the last call to Blood on this thread failed, or 0.
    safe fn blood_last_trap_code() -> i32;
    /// The message for that. Valid until the next call.
    safe fn blood_last_trap_msg() -> *const c_char;
}

fn main(_: usize) -> u64 {
    // SAFETY: nothing called a C function yet, and there is one thread.
    let ready = unsafe { libc_shim::init(SPACE, MEMORY, print) };
    if ready.and_then(|()| service::ready()).is_err() {
        return 1;
    }
    let mut visits = 0;
    let mut next = CALLS.recv();
    while let Ok(request) = next {
        let reply = answer(request.message, &mut visits);
        if blood_last_trap_code() != 0 {
            let message = blood_last_trap_msg();
            if !message.is_null() {
                // SAFETY: Blood returns null or a C string.
                print(unsafe { CStr::from_ptr(message) }.to_bytes());
                print(b"\r\n");
            }
            // Its state may be broken, so let init start a new copy.
            return 2;
        }
        next = CALLS.reply_recv(reply);
    }
    1
}

fn answer(request: Message, visits: &mut u64) -> Message {
    let [first, ..] = request.words;
    let result = match request.label & 0xffff_ffff {
        GREET => {
            let bytes = request.words.map(u64::to_le_bytes);
            let name = bytes.as_flattened().get(..(request.label >> 32) as usize);
            name.and_then(|name| greet(name, visits))
        }
        SUM if first <= MAX_SUM => Some(greeter_sum(first)),
        CRASH => Some(greeter_crash(first).into()),
        _ => None,
    };
    Message {
        label: if result.is_some() { OK } else { REFUSED },
        words: [result.unwrap_or(0), 0, 0, 0],
    }
}

fn greet(name: &[u8], visits: &mut u64) -> Option<u64> {
    // SAFETY: the name is valid for the whole call.
    let result = unsafe { greeter_greet(name.as_ptr(), name.len(), *visits + 1) };
    if result != 0 {
        return None;
    }
    *visits += 1;
    Some(*visits)
}

/// What Blood calls to print.
///
/// # Safety
/// `text` must have `length` bytes.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_write(text: *const u8, length: usize) -> i32 {
    if length == 0 {
        return 0;
    }
    // SAFETY: Blood passes a valid slice.
    let text = unsafe { slice::from_raw_parts(text, length) };
    match write(text) {
        Some(()) => 0,
        None => -1,
    }
}

/// For messages from Blood's runtime, such as why it crashed.
fn print(text: &[u8]) {
    let _ = write(text);
}

fn write(text: &[u8]) -> Option<()> {
    // Looked up every time, which costs a call but needs no state.
    let display: Endpoint = look_up("display").ok()?;
    let mut parts = text.chunks(serial::SHORT);
    let result = parts.try_for_each(|part| serial::write(display, part));
    rt::object::delete(display.0).ok()?;
    result.ok()
}
