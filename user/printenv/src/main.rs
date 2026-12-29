//! Prints the environment variables, or only the values of those that the arguments
//! name.

#![no_std]
#![no_main]

use minux_libc::text;
use rt::start;

rt::entry!(main);

fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    let Ok((results, _)) = (unsafe { text::start() }) else {
        return 2;
    };
    // It has nothing to do if nobody reads that.
    let print = |text: &[u8]| {
        let _ = results.print(text).and_then(|()| results.print(b"\n"));
    };
    let page = start::page();
    let mut names = page.arguments().skip(1).peekable();
    if names.peek().is_none() {
        page.environment().for_each(|v| print(v.to_bytes()));
        return 0;
    }
    let mut missing = 0;
    for name in names {
        match name.to_str().ok().and_then(start::variable) {
            Some(value) => print(value.as_bytes()),
            None => missing = 1,
        }
    }
    missing
}
