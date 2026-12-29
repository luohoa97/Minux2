//! A service that adds two numbers.

#![no_std]
#![no_main]

use core::arch::asm;
use rt::{
    Message,
    service::{self, CALLS},
};

rt::entry!(main);

/// A bug, for init's tests: this label crashes the service.
const CRASH: u64 = 666;

fn main(_: usize) -> u64 {
    if service::ready().is_err() {
        return 1;
    }
    let mut next = CALLS.recv();
    while let Ok(request) = next {
        if request.message.label == CRASH {
            // SAFETY: ends the program.
            unsafe { asm!("ud2", options(noreturn)) }
        }
        let [a, b, ..] = request.message.words;
        next = CALLS.reply_recv(Message {
            words: [a.wrapping_add(b), 0, 0, 0],
            ..Message::default()
        });
    }
    1
}
