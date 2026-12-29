//! Turns device interrupts into notifications.

use crate::{
    ipc,
    port::{inb, outb},
};
use kcore::ipc::Notifier;

const LINES: usize = 16;

const PRIMARY_COMMAND: u16 = 0x20;
const PRIMARY_DATA: u16 = 0x21;
const SECONDARY_COMMAND: u16 = 0xa0;
const SECONDARY_DATA: u16 = 0xa1;
const END_OF_INTERRUPT: u8 = 0x20;

/// Who gets each line's interrupts. The notification may be gone by now.
static mut BINDINGS: [Option<Notifier>; LINES] = [None; LINES];

/// Whether programs can have a line. The kernel needs 0 for the timer, and 2
/// links the two controllers. Glitches show up as 7 and 15.
pub const fn is_available(line: u16) -> bool {
    !matches!(line, 0 | 2 | 7 | 15) && line < LINES as u16
}

/// Notifies `to` from now on whenever an interrupt arrives, and turns the line
/// on.
pub fn bind(line: u16, to: Notifier) {
    assert!(is_available(line));
    crate::thread::assert_interrupts_off();
    // SAFETY: with interrupts off on one CPU, nothing else is using this.
    unsafe { BINDINGS[usize::from(line)] = Some(to) };
    unmask(line);
}

/// Handles an interrupt. The line stays off until the driver has dealt with the
/// device, which would otherwise interrupt again at once.
pub fn on_interrupt(line: u16) {
    mask(line);
    end(line);
    // SAFETY: interrupts are off while the kernel handles one.
    if let Some(to) = unsafe { BINDINGS[usize::from(line)] } {
        ipc::signal(to);
    }
}

/// Lets the controllers deliver the next interrupt.
pub fn end(line: u16) {
    // SAFETY: this only tells them that the interrupt was handled.
    unsafe {
        if line >= 8 {
            outb(SECONDARY_COMMAND, END_OF_INTERRUPT);
        }
        outb(PRIMARY_COMMAND, END_OF_INTERRUPT);
    }
}

fn mask(line: u16) {
    let (port, bit) = mask_bit(line);
    // SAFETY: turning a line off has no other effect.
    unsafe { outb(port, inb(port) | bit) };
}

pub fn unmask(line: u16) {
    let (port, bit) = mask_bit(line);
    // SAFETY: the kernel has a handler for every line.
    unsafe { outb(port, inb(port) & !bit) };
}

const fn mask_bit(line: u16) -> (u16, u8) {
    if line < 8 {
        (PRIMARY_DATA, 1 << line)
    } else {
        (SECONDARY_DATA, 1 << (line - 8))
    }
}

/// Sets up both controllers, with every line off except the link between them.
///
/// # Safety
/// Call once, with interrupts off, when the IDT has gates for 16 lines from
/// `base` on.
pub unsafe fn init(base: u8) {
    // SAFETY: the caller loaded the gates, and this only programs the
    // controllers.
    unsafe {
        outb(PRIMARY_COMMAND, 0x11); // initialise, expect three more bytes
        outb(SECONDARY_COMMAND, 0x11);
        // Move the lines off the CPU exception vectors.
        outb(PRIMARY_DATA, base);
        outb(SECONDARY_DATA, base + 8);
        outb(PRIMARY_DATA, 1 << 2); // the secondary is on line 2
        outb(SECONDARY_DATA, 2);
        outb(PRIMARY_DATA, 0x01); // 8086 mode
        outb(SECONDARY_DATA, 0x01);
        outb(PRIMARY_DATA, !(1 << 2));
        outb(SECONDARY_DATA, !0);
    }
}
