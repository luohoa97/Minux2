//! `sudo` and `su`. There is no user with more power than others here: programs only have
//! what they were handed, and this one was handed the terminal.

#![no_std]
#![no_main]

use minux_libc::text;
use rt::start;

rt::entry!(main);

/// Always fails, so that no script believes that it worked.
fn main(_: usize) -> u64 {
    // SAFETY: nothing else ran yet, and there is one thread.
    if let Ok((_, problems)) = unsafe { text::start() } {
        let name = start::page().arguments().next();
        let answer: &[u8] = match name.map(|name| name.to_bytes()) {
            Some(b"su") => b"it's just us here\n",
            _ => b"who?\n",
        };
        // It has nothing to do if nobody reads that.
        let _ = problems.print(answer);
    }
    1
}
