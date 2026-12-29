//! The screen's memory, for the one program that has it.

use crate::{
    console::Canvas,
    display::Color,
    loader::add_tables,
    object::{map_screen, screen},
};
use abi::{Error, FRAME_SIZE};

/// Nothing else in this program uses addresses from here on.
const START: u64 = 0x10_0000_0000;

/// Only one may exist, because it writes to fixed addresses.
pub struct Pixels {
    width: u32,
    height: u32,
    /// Pixels from one row to the next.
    row: usize,
}

impl Pixels {
    /// Maps the whole screen, with page tables from `memory`.
    pub fn map(handle: u64, space: u64, memory: u64) -> Result<Self, Error> {
        let screen = screen(handle)?;
        let number = |n: u64| u32::try_from(n).map_err(|_| Error::NoDevice);
        for page in 0..(screen.row * screen.height).div_ceil(FRAME_SIZE) {
            let address = START + page * FRAME_SIZE;
            // SAFETY: nothing uses the address, and the screen is only ever
            // written to, with volatile writes.
            let map = || unsafe { map_screen(space, handle, address, page) };
            match map() {
                Err(Error::NoPageTable) => {
                    add_tables(memory, space, address)?;
                    map()?;
                }
                result => result?,
            }
        }
        Ok(Self {
            width: number(screen.width)?,
            height: number(screen.height)?,
            row: screen.row as usize / size_of::<Color>(),
        })
    }

    /// Copies pixels to a part of one row, which must be on the screen.
    pub fn write(&mut self, x: usize, y: usize, colors: &[Color]) {
        assert!(x + colors.len() <= self.width as usize && y < self.height as usize);
        for (x, color) in (x..).zip(colors) {
            // SAFETY: `map` mapped every row, and the pixel is in one of them.
            unsafe {
                (START as *mut Color)
                    .add(y * self.row + x)
                    .write_volatile(*color)
            };
        }
    }
}

impl Canvas for Pixels {
    fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn set(&mut self, x: u32, y: u32, color: Color) {
        assert!(x < self.width);
        self.write(x as usize, y as usize, &[color]);
    }
}
