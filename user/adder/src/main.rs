//! Two programs in one file: a server that adds two numbers, and its client.

#![no_std]
#![no_main]

use core::fmt::Write;
use rt::{Endpoint, Log, Message};

rt::entry!(main);

/// What the kernel gives both programs.
const LOG: Log = Log(0);
const ADDER: Endpoint = Endpoint(1);

fn main(is_client: usize) -> u64 {
    let result = if is_client == 1 {
        client()
    } else {
        serve_once()
    };
    result.is_none().into()
}

fn client() -> Option<()> {
    let request = Message {
        words: [2, 3, 0, 0],
        ..Message::default()
    };
    let reply = ADDER.call(request).ok()?;
    writeln!(
        { LOG },
        "client: the server says 2 + 3 = {}",
        reply.words[0]
    )
    .ok()
}

fn serve_once() -> Option<()> {
    let (badge, request) = ADDER.recv().ok()?;
    let [a, b, ..] = request.words;
    writeln!({ LOG }, "server: client {badge} wants {a} + {b}").ok()?;
    let sum = Message {
        words: [a.wrapping_add(b), 0, 0, 0],
        ..Message::default()
    };
    rt::reply(sum).ok()
}
