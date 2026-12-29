//! Reports test results through QEMU's `isa-debug-exit` device.

use crate::{halt, port::outb};

const DEBUG_EXIT: u16 = 0xf4;

/// QEMU exits with `(code << 1) | 1`, so these become 33 and 35.
#[derive(Clone, Copy)]
#[repr(u8)]
pub enum ExitCode {
    Success = 0x10,
    Failure = 0x11,
}

/// Ends the QEMU process. Without the device, which only test runs attach,
/// this halts instead.
pub fn exit(code: ExitCode) -> ! {
    // SAFETY: the port is either the debug-exit device or unused.
    unsafe { outb(DEBUG_EXIT, code as u8) };
    halt()
}
