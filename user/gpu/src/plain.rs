//! The picture that the bootloader set up. Every computer has one. A program can only copy
//! pixels there, and can't choose another size.

use abi::Error;
use rt::{
    display::Color,
    gpu::Area,
    object::screen,
    screen::{Flipper, Pixels},
};

use crate::{FLIP_PORTS, MEMORY, SCREEN, SPACE};

/// How many pixels to copy at once.
const PART: usize = 512;

pub struct Plain {
    pixels: Pixels,
    flipper: Flipper,
    size: (u32, u32),
    /// The one to draw to. If there are two, the screen shows the other one.
    next: usize,
    /// What the next picture misses, because it was new when that wasn't visible.
    missing: [Area; 4],
}

impl Plain {
    pub fn set_up() -> Result<Self, Error> {
        let size = screen(SCREEN)?;
        let number = |n: u64| u32::try_from(n).map_err(|_| Error::NoDevice);
        let size = (number(size.width)?, number(size.height)?);
        let pixels = Pixels::map_pictures(SCREEN, SPACE, MEMORY, 2)?;
        Ok(Self {
            flipper: Flipper::new(FLIP_PORTS, &pixels)?,
            next: pixels.pictures() - 1,
            pixels,
            size,
            missing: [Area::default(); 4],
        })
    }

    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Copies parts of a picture, which has rows of `width` pixels. If there is room for two,
    /// nobody sees that before it's done.
    ///
    /// # Safety
    /// All of the areas must be mapped at `picture`.
    pub unsafe fn draw(&mut self, picture: *const Color, width: u32, areas: [Area; 4]) {
        let missing = core::mem::replace(&mut self.missing, areas);
        let is_alone = self.pixels.pictures() == 1;
        let missing = missing.into_iter().filter(|_| !is_alone);
        for area in areas.into_iter().chain(missing) {
            // An older one may have been larger.
            let right = u32::from(area.right).min(self.size.0).min(width) as usize;
            let bottom = u32::from(area.bottom).min(self.size.1);
            for y in u32::from(area.top)..bottom {
                for x in (usize::from(area.left)..right).step_by(PART) {
                    let mut part = [0; PART];
                    let part = &mut part[..PART.min(right - x)];
                    // SAFETY: the caller says that it's mapped. Its owner could change it
                    // meanwhile, so there are no references to it.
                    unsafe {
                        let from = picture.add(y as usize * width as usize + x);
                        part.as_mut_ptr().copy_from_nonoverlapping(from, part.len());
                    }
                    self.pixels.write_to(self.next, x, y as usize, part);
                }
            }
        }
        if !is_alone {
            // It has the ports, so nothing can go wrong.
            let _ = self.flipper.show(self.next);
            self.next = 1 - self.next;
        }
    }
}
