//! The screen's memory.

use abi::{Error, FRAME_SIZE};
use rt::{
    display::{Color, Rectangle},
    loader::add_tables,
    object::{map_screen, screen},
};

/// Nothing else in this program uses addresses from here on.
const START: u64 = 0x10_0000_0000;

pub struct Pixels {
    pub width: u32,
    pub height: u32,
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

    /// Sets one pixel, which must be on the screen.
    pub fn set(&mut self, x: u32, y: u32, color: Color) {
        assert!(x < self.width && y < self.height);
        let offset = y as usize * self.row + x as usize;
        // SAFETY: `map` mapped every row, and the pixel is in one of them.
        unsafe { (START as *mut Color).add(offset).write_volatile(color) };
    }

    /// Fills the part of a rectangle that is on the screen.
    pub fn fill(&mut self, area: Rectangle, color: Color) {
        let right = area.left.saturating_add(area.width).min(self.width);
        let bottom = area.top.saturating_add(area.height).min(self.height);
        for y in area.top..bottom {
            for x in area.left..right {
                self.set(x, y, color);
            }
        }
    }
}
