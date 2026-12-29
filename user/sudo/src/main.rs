//! `sudo` and `su`. There is no user with more power than others here: programs only have
//! what they were handed, and this one was handed the terminal.

#![no_std]
#![no_main]

use rt::{Endpoint, shell::CONSOLE, start, text};

rt::entry!(main);

/// Always fails, so that no script believes that it worked.
fn main(_: usize) -> u64 {
    if let Ok(console) = start::capability(CONSOLE) {
        let name = start::page().arguments().next();
        let answer: &[u8] = match name.map(|name| name.to_bytes()) {
            Some(b"su") => b"it's just us here\n",
            _ => b"who?\n",
        };
        // It has nothing to do if the terminal is gone.
        let _ = text::write_all(Endpoint(console), answer);
    }
    1
}
