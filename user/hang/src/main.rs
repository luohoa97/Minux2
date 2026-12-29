//! Opens a window, and then never does anything again. Something to try Ctrl-C in
//! the shell on.

#![no_std]
#![no_main]

use window::Terminal;

rt::entry!(main);

fn main(_: usize) -> u64 {
    // SAFETY: this is the only one.
    match unsafe { Terminal::from_shell("Hang", (560, 392)) } {
        Ok(mut terminal) => {
            let _ = terminal.print("This program hangs on purpose.");
            let _ = terminal.read_until(0);
            // Uses the CPU, but reads no events.
            loop {
                core::hint::black_box(());
            }
        }
        Err(error) => error as u64,
    }
}
