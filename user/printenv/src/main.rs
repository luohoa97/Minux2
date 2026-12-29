//! Prints the environment variables, or only the values of those that the arguments
//! name.

#![no_std]
#![no_main]

use rt::{Endpoint, shell::CONSOLE, start, text};

rt::entry!(main);

fn main(_: usize) -> u64 {
    let Ok(console) = start::capability(CONSOLE) else {
        return 2;
    };
    // It has nothing to do if the terminal is gone.
    let print = |text: &[u8]| {
        let _ = text::write_all(Endpoint(console), text);
        let _ = text::write_all(Endpoint(console), b"\n");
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
