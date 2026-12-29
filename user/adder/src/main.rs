//! A service that adds two numbers. With argument 1 it passes every request on
//! to another adder instead.

#![no_std]
#![no_main]

use core::arch::asm;
use rt::{
    Endpoint, Message,
    names::look_up,
    service::{self, CALLS},
    sleep,
};

rt::entry!(main);

/// Bugs, for init's tests: this label crashes the service.
const CRASH: u64 = 666;
/// And this one makes it hang.
const HANG: u64 = 667;
/// This makes it answer after as many milliseconds as the first number.
const TAKE_LONG: u64 = 668;

/// The label of a reply when the other adder failed.
const FAILED: u64 = 1;

fn main(argument: usize) -> u64 {
    let other = match argument {
        0 => None,
        _ => match look_up("adder") {
            Ok(adder) => Some(adder),
            Err(_) => return 1,
        },
    };
    if service::ready().is_err() {
        return 1;
    }
    let mut next = CALLS.recv();
    while let Ok(request) = next {
        next = CALLS.reply_recv(match other {
            Some(other) => pass_on(other, request.message),
            None => add(request.message),
        });
    }
    1
}

fn pass_on(other: Endpoint, request: Message) -> Message {
    other.call(request).unwrap_or(Message {
        label: FAILED,
        ..Message::default()
    })
}

fn add(request: Message) -> Message {
    match request.label {
        // SAFETY: ends the program.
        CRASH => unsafe { asm!("ud2", options(noreturn)) },
        HANG => loop {
            core::hint::spin_loop();
        },
        TAKE_LONG => sleep(request.words[0]),
        _ => {}
    }
    let [a, b, ..] = request.words;
    Message {
        words: [a.wrapping_add(b), 0, 0, 0],
        ..Message::default()
    }
}
