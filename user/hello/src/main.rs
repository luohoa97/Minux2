//! The first Minux program.

#![no_std]
#![no_main]

rt::entry!(main);

/// The kernel gives this program a log capability in its first slot.
const LOG: rt::Log = rt::Log(0);

fn main(_: usize) -> u64 {
    match LOG.write("hello from userspace\n") {
        Ok(()) => 0,
        Err(_) => 1,
    }
}
