//! Opens a window, and then never does anything again. Something to try the
//! shell's `stop` on.

#![no_std]
#![no_main]

use rt::shell::{COMPOSITOR, MEMORY, SPACE};
use window::{Options, Terminal};

rt::entry!(main);

fn main(_: usize) -> u64 {
    let options = Options {
        compositor: COMPOSITOR,
        space: SPACE,
        memory: MEMORY,
        title: "Hang",
        size: (560, 392),
    };
    // SAFETY: this is the only one.
    match unsafe { Terminal::open(options) } {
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
