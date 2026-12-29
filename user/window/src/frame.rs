//! The pixels of a window: two buffers, and a frame with a title around the
//! program's own part.

use rt::{
    console::{Canvas, draw_character},
    display::{CHARACTER, Color, Rectangle},
};

/// Around the program's part, in pixels.
const BORDER: u32 = 2;
/// How high the title bar is.
pub const TITLE: u32 = 24;

const ACTIVE: Color = 0x3d_6f_9e;
const INACTIVE: Color = 0x4a_4f_57;
const TITLE_TEXT: Color = 0xff_ff_ff;

/// What is where in a window.
#[derive(Debug, PartialEq, Eq)]
pub enum Part {
    Title,
    Close,
    Other,
}

/// The program draws on the one that isn't on the screen.
pub struct Buffers {
    /// Of the first buffer. The second one follows.
    address: u64,
    /// Which buffer to draw on.
    back: u64,
    width: u32,
    height: u32,
    /// What changed on it since they were the same, with the frame.
    damage: Option<Rectangle>,
}

/// The size of a whole window whose own part has this size.
pub fn outer_size((width, height): (u32, u32)) -> (u32, u32) {
    (width + 2 * BORDER, height + TITLE + BORDER)
}

/// The size of a buffer in bytes.
pub fn buffer_bytes((width, height): (u32, u32)) -> u64 {
    u64::from(width) * u64::from(height) * size_of::<Color>() as u64
}

impl Buffers {
    /// # Safety
    /// Two buffers of this size must be mapped at the address from now on, with
    /// nothing else in this program using them. Other programs may only read.
    pub unsafe fn new(address: u64, (width, height): (u32, u32)) -> Self {
        Self {
            address,
            back: 0,
            width,
            height,
            damage: None,
        }
    }

    fn pixel(&self, buffer: u64, x: u32, y: u32) -> *mut Color {
        assert!(x < self.width && y < self.height);
        let start = self.address + buffer * buffer_bytes((self.width, self.height));
        let offset = y as usize * self.width as usize + x as usize;
        (start as *mut Color).wrapping_add(offset)
    }

    /// Which buffer to show, and what changed on it. There is none if nothing
    /// did.
    pub fn damage(&self) -> Option<(u64, Rectangle)> {
        self.damage.map(|damage| (self.back, damage))
    }

    /// The buffer is on the screen now, and the other one is free.
    pub fn swap(&mut self) {
        let front = self.back;
        self.back = 1 - self.back;
        let Some(damage) = self.damage.take() else {
            return;
        };
        for y in damage.top..damage.top + damage.height {
            let from = self.row(front, damage.left, y, damage.width);
            let to = self.row(self.back, damage.left, y, damage.width);
            for x in 0..damage.width as usize {
                // SAFETY: both pixels are inside their buffers, which `new`
                // promises are mapped.
                unsafe { to.add(x).write_volatile(from.add(x).read_volatile()) };
            }
        }
    }

    /// Where a part of a row starts, all of which is inside the buffer.
    fn row(&self, buffer: u64, x: u32, y: u32, width: u32) -> *mut Color {
        assert!(width > 0 && x + width <= self.width);
        self.pixel(buffer, x, y)
    }

    /// Fills the program's part with a picture of the same size.
    pub fn draw_picture(&mut self, picture: &[Color]) {
        let (width, height) = self.size();
        assert!(picture.len() == width as usize * height as usize);
        for (y, colors) in (TITLE..).zip(picture.chunks(width as usize)) {
            let row = self.row(self.back, BORDER, y, width);
            for (x, color) in colors.iter().enumerate() {
                // SAFETY: the row is inside the buffer, which `new` promises is
                // mapped.
                unsafe { row.add(x).write_volatile(*color) };
            }
        }
        self.changed(Rectangle {
            left: 0,
            top: 0,
            width,
            height,
        });
    }

    pub fn draw_frame(&mut self, title: &str, active: bool) {
        let mut whole = Whole(self);
        let color = if active { ACTIVE } else { INACTIVE };
        let (width, height) = whole.size();
        let mut fill = |left, top, width, height| {
            let area = Rectangle {
                left,
                top,
                width,
                height,
            };
            whole.fill(area, color);
        };
        fill(0, 0, width, TITLE);
        fill(0, TITLE, BORDER, height - TITLE);
        fill(width - BORDER, TITLE, BORDER, height - TITLE);
        fill(0, height - BORDER, width, BORDER);
        let top = (TITLE - CHARACTER.1) / 2;
        let mut write = |left, character| {
            draw_character(&mut whole, (left, top), character, TITLE_TEXT, color);
        };
        let room = (close_button(width) / CHARACTER.0).saturating_sub(1) as usize;
        for (left, character) in (CHARACTER.0..)
            .step_by(CHARACTER.0 as usize)
            .zip(title.bytes().take(room))
        {
            write(left, character);
        }
        write(close_button(width) + (TITLE - CHARACTER.0) / 2, b'x');
    }

    /// What is at a place in the window.
    pub fn part(&self, x: i32, y: i32) -> Part {
        let is_title = (0..TITLE as i32).contains(&y);
        match is_title {
            true if x >= close_button(self.width) as i32 => Part::Close,
            true => Part::Title,
            false => Part::Other,
        }
    }

    fn add_damage(&mut self, area: Rectangle) {
        let right = area.left.saturating_add(area.width).min(self.width);
        let bottom = area.top.saturating_add(area.height).min(self.height);
        if area.left >= right || area.top >= bottom {
            return;
        }
        let old = self.damage.unwrap_or(area);
        let (left, top) = (old.left.min(area.left), old.top.min(area.top));
        self.damage = Some(Rectangle {
            left,
            top,
            width: right.max((old.left + old.width).min(self.width)) - left,
            height: bottom.max((old.top + old.height).min(self.height)) - top,
        });
    }
}

/// Where the close button starts. It goes up to the right edge.
fn close_button(width: u32) -> u32 {
    width - TITLE
}

/// The part of a window that belongs to the program.
impl Canvas for Buffers {
    fn size(&self) -> (u32, u32) {
        (self.width - 2 * BORDER, self.height - TITLE - BORDER)
    }

    fn set(&mut self, x: u32, y: u32, color: Color) {
        let (width, height) = self.size();
        assert!(x < width && y < height);
        Whole(self).set(x + BORDER, y + TITLE, color);
    }

    fn changed(&mut self, area: Rectangle) {
        let (width, height) = self.size();
        self.add_damage(Rectangle {
            left: area.left.saturating_add(BORDER),
            top: area.top.saturating_add(TITLE),
            width: area.width.min(width),
            height: area.height.min(height),
        });
    }
}

/// All of the window.
struct Whole<'a>(&'a mut Buffers);

impl Canvas for Whole<'_> {
    fn size(&self) -> (u32, u32) {
        (self.0.width, self.0.height)
    }

    fn set(&mut self, x: u32, y: u32, color: Color) {
        // SAFETY: the pixel is inside its buffer, which `Buffers::new` promises
        // is mapped.
        unsafe { self.0.pixel(self.0.back, x, y).write_volatile(color) };
    }

    fn changed(&mut self, area: Rectangle) {
        self.0.add_damage(area);
    }
}
