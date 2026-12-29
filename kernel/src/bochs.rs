//! Finds out how much memory a Bochs display adapter has. QEMU's normal screen
//! is one. Programs can only map as much of it as the kernel knows about, and the
//! bootloader reports a single picture. Everything else is up to the driver.

use crate::{
    kernel::Screen,
    port::{inw, outw},
};

const INDEX: u16 = 0x1ce;
const DATA: u16 = 0x1cf;

const ID: u16 = 0;
const WIDTH: u16 = 1;
const HEIGHT: u16 = 2;
const BITS_PER_PIXEL: u16 = 3;
const VIRTUAL_WIDTH: u16 = 6;
const LEFT: u16 = 8;
const TOP: u16 = 9;
/// In units of 64 KiB.
const MEMORY: u16 = 10;

fn read(register: u16) -> u64 {
    // SAFETY: selecting and reading a register changes nothing on the screen.
    unsafe {
        outw(INDEX, register);
        inw(DATA).into()
    }
}

/// The size in bytes, if this adapter shows `screen` from the start of its
/// memory.
pub fn memory_size(screen: &Screen) -> Option<u64> {
    // Older ones can't tell the size.
    if !(0xb0c4..=0xb0cf).contains(&read(ID)) {
        return None;
    }
    let size = read(MEMORY) << 16;
    let matches = read(WIDTH) == screen.width
        && read(HEIGHT) == screen.height
        && read(BITS_PER_PIXEL) == 32
        && read(VIRTUAL_WIDTH) * 4 == screen.row
        && (read(LEFT), read(TOP)) == (0, 0)
        // Devices put their memory at a multiple of its size.
        && size.is_power_of_two()
        && screen.address.is_multiple_of(size)
        && size >= screen.size;
    matches.then_some(size)
}
