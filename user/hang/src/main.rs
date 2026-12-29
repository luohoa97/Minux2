//! Opens a window or prints a line, and then never does anything again. Something to
//! try Ctrl-C in the shell on.

#![no_std]
#![no_main]

use rt::{Endpoint, shell::CONSOLE, start::capability, text};
use window::Window;

rt::entry!(main);

const TEXT: &str = "This program hangs on purpose.";

fn main(_: usize) -> u64 {
    // SAFETY: this is the only one.
    match unsafe { Window::from_shell("Hang", (560, 392)) } {
        Ok(Some(mut window)) => {
            window.console().print(TEXT.as_bytes());
            let _ = window.read(Some(0));
        }
        Ok(None) => {
            if let Ok(console) = capability(CONSOLE) {
                let _ = text::write_all(Endpoint(console), TEXT.as_bytes());
            }
        }
        Err(error) => return error as u64,
    }
    // Uses the CPU, but reads no events.
    loop {
        core::hint::black_box(());
    }
}
