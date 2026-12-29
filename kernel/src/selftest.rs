//! Tests that run inside the booted kernel, picked with `test=<name>` on the
//! kernel command line. `xtask` checks the serial output and exit code.

use crate::{println, qemu};

pub fn run(name: &str) -> ! {
    match name {
        "boot" => {}
        "format" => println!("dec={} hex={:#x} str={}", -42, 0xdead_beef_u32, "ok"),
        "panic" => panic!("deliberate test panic"),
        "nested-panic" => panic!("{}", PanicsWhenPrinted),
        _ => panic!("unknown test {name:?}"),
    }
    println!("test {name}: ok");
    qemu::exit(qemu::ExitCode::Success)
}

struct PanicsWhenPrinted;

impl core::fmt::Display for PanicsWhenPrinted {
    fn fmt(&self, _: &mut core::fmt::Formatter) -> core::fmt::Result {
        panic!("panicked while printing a panic")
    }
}
