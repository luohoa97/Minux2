//! Polled 16550 UART driver for COM1, which carries kernel logs and panics.
//!
//! There is no lock: the kernel runs on one CPU with interrupts off, and a
//! lock would deadlock if a panic happened while printing.

use crate::port::{inb, outb};
use core::fmt::{self, Write};

const COM1: u16 = 0x3f8;

const DATA: u16 = COM1;
const INTERRUPT_ENABLE: u16 = COM1 + 1;
const FIFO_CONTROL: u16 = COM1 + 2;
const LINE_CONTROL: u16 = COM1 + 3;
const MODEM_CONTROL: u16 = COM1 + 4;
const LINE_STATUS: u16 = COM1 + 5;

const DATA_READY: u8 = 1 << 0;
const TRANSMIT_EMPTY: u8 = 1 << 5;

/// Polls before giving up, so a missing or stuck UART can't hang the kernel.
const SPIN_LIMIT: u32 = 1_000_000;

#[derive(Debug)]
pub struct SelfTestFailed;

/// Sets COM1 to 115200 baud, 8N1, and checks it with a loopback byte.
pub fn init() -> Result<(), SelfTestFailed> {
    const PROBE: u8 = 0xa5;
    // SAFETY: these are COM1's registers. The UART does no DMA, and its
    // interrupts are switched off.
    unsafe {
        outb(INTERRUPT_ENABLE, 0);
        outb(LINE_CONTROL, 0x80); // expose the baud divisor
        outb(DATA, 1); // divisor 1 = 115200 baud
        outb(INTERRUPT_ENABLE, 0);
        outb(LINE_CONTROL, 0x03); // 8 data bits, no parity, 1 stop bit
        outb(FIFO_CONTROL, 0x07); // enable and clear both FIFOs

        outb(MODEM_CONTROL, 0x10); // loopback
        outb(DATA, PROBE);
        let echoed = wait_for(DATA_READY) && inb(DATA) == PROBE;
        outb(MODEM_CONTROL, 0x03); // normal operation, DTR and RTS on
        if echoed { Ok(()) } else { Err(SelfTestFailed) }
    }
}

fn wait_for(status: u8) -> bool {
    // SAFETY: reading the line status register has no memory side effects.
    (0..SPIN_LIMIT).any(|_| unsafe { inb(LINE_STATUS) } & status != 0)
}

fn write_byte(byte: u8) {
    if wait_for(TRANSMIT_EMPTY) {
        // SAFETY: writing COM1's data register only sends a byte.
        unsafe { outb(DATA, byte) };
    }
}

/// Prints text from a program. Control characters could rewrite earlier output
/// on a terminal, so only line breaks get through.
pub fn write_untrusted(text: &[u8]) {
    for &byte in text {
        match byte {
            b'\n' => {
                write_byte(b'\r');
                write_byte(b'\n');
            }
            b' '..=b'~' => write_byte(byte),
            _ => write_byte(b'?'),
        }
    }
}

pub struct Serial;

impl Write for Serial {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for byte in s.bytes() {
            if byte == b'\n' {
                write_byte(b'\r');
            }
            write_byte(byte);
        }
        Ok(())
    }
}

#[macro_export]
macro_rules! println {
    ($($arg:tt)*) => {{
        use core::fmt::Write;
        // Serial::write_str never fails.
        let _ = writeln!($crate::serial::Serial, $($arg)*);
    }};
}
