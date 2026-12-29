//! The screen's memory, for the one program that has it.

use crate::{
    console::Canvas,
    display::Color,
    loader::add_tables,
    object::{map_screen, port_write_16, screen},
};
use abi::{Error, FRAME_SIZE};

/// Nothing else in this program uses addresses from here on.
const START: u64 = 0x50_0000_0000;

/// Only one may exist, because it writes to fixed addresses.
pub struct Pixels {
    width: u32,
    height: u32,
    /// Pixels from one row to the next.
    row: usize,
    pictures: usize,
}

impl Pixels {
    /// Maps the whole screen, with page tables from `memory`.
    pub fn map(handle: u64, space: u64, memory: u64) -> Result<Self, Error> {
        Self::map_pictures(handle, space, memory, 1)
    }

    /// Maps memory for several pictures, or as many as the screen has. Only the
    /// first is visible until a [`Flipper`] shows another.
    pub fn map_pictures(handle: u64, space: u64, memory: u64, most: u64) -> Result<Self, Error> {
        let screen = screen(handle)?;
        let number = |n: u64| u32::try_from(n).map_err(|_| Error::NoDevice);
        let picture = screen.row * screen.height;
        let pictures = (screen.pages * FRAME_SIZE / picture).clamp(1, most);
        for page in 0..(picture * pictures).div_ceil(FRAME_SIZE) {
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
            pictures: pictures as usize,
        })
    }

    pub fn pictures(&self) -> usize {
        self.pictures
    }

    /// Copies pixels to a part of one row, which must be on the screen.
    pub fn write(&mut self, x: usize, y: usize, colors: &[Color]) {
        self.write_to(0, x, y, colors);
    }

    /// The same for any picture.
    pub fn write_to(&mut self, picture: usize, x: usize, y: usize, colors: &[Color]) {
        assert!(x + colors.len() <= self.width as usize && y < self.height as usize);
        assert!(picture < self.pictures);
        let y = picture * self.height as usize + y;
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

/// Chooses which picture a Bochs display adapter shows. It switches between two
/// refreshes, so nobody sees a half of each.
pub struct Flipper {
    ports: u64,
    height: u16,
}

impl Flipper {
    /// The ports it needs, first and last.
    pub const PORTS: (u16, u16) = (0x1ce, 0x1d0);

    /// Uses a capability for [`Self::PORTS`].
    pub fn new(ports: u64, pixels: &Pixels) -> Result<Self, Error> {
        let height = u16::try_from(pixels.height).map_err(|_| Error::NoDevice)?;
        Ok(Self { ports, height })
    }

    pub fn show(&mut self, picture: usize) -> Result<(), Error> {
        const TOP: u16 = 9;
        port_write_16(self.ports, 0x1ce, TOP)?;
        port_write_16(self.ports, 0x1cf, picture as u16 * self.height)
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
