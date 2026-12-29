//! The pixels of a window: two buffers, and a frame with a title around the
//! program's own part.

use rt::{
    console::{Canvas, draw_character},
    display::{CHARACTER, Color, Rectangle},
};
use wayland::protocol::edge;

/// Around the program's part, in pixels.
const BORDER: u32 = 2;
/// How high the title bar is.
pub const TITLE: u32 = 24;

const ACTIVE: Color = 0x3d_6f_9e;
const INACTIVE: Color = 0x4a_4f_57;
const TITLE_TEXT: Color = 0xff_ff_ff;
/// How large the picture on a button is.
const ICON: u32 = 10;

/// How far from the edge someone can still drag it, and from a corner.
const EDGE: i32 = 5;
const CORNER: i32 = 16;

/// What is where in a window.
#[derive(Debug, PartialEq, Eq)]
pub enum Part {
    Title,
    Maximize,
    Close,
    /// With the numbers of the edges.
    Edge(u32),
    Other,
}

/// What a window looks like, besides its size.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub active: bool,
    /// Whether there is a button to maximize it.
    pub can_maximize: bool,
    /// Whether someone can drag its edges.
    pub can_resize: bool,
}

/// Memory for one of the two pictures.
#[derive(Clone, Copy, Default)]
pub struct Slot {
    pub address: u64,
    /// In bytes.
    pub capacity: u64,
    /// Width and height in pixels, or zeros if there is no picture yet.
    pub size: (u32, u32),
}

/// The program draws on the one that isn't on the screen.
///
/// Its own part always has the same size. If there is more room, it is in the middle
/// of a black area, except for pictures, which get larger.
pub struct Buffers {
    slots: [Slot; 2],
    /// Which one to draw on.
    back: usize,
    own: (u32, u32),
    framed: bool,
    /// Where the last picture is.
    picture: Rectangle,
    /// What changed on it since they were the same, with the frame.
    damage: Option<Rectangle>,
    /// What the other one shows and this one doesn't yet.
    missing: Option<Rectangle>,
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
    /// There is no memory yet, so nothing can be drawn before [`Self::set_slot`] and
    /// [`Self::lay_out`].
    pub fn new(own: (u32, u32)) -> Self {
        Self {
            slots: [Slot::default(); 2],
            back: 0,
            own,
            framed: true,
            picture: Rectangle {
                left: 0,
                top: 0,
                width: 0,
                height: 0,
            },
            damage: None,
            missing: None,
        }
    }

    pub fn slot(&self, index: usize) -> Slot {
        self.slots[index]
    }

    /// # Safety
    /// Memory for a picture of this size must be mapped at the address from now on,
    /// with nothing else in this program using it. Other programs may only read.
    pub unsafe fn set_slot(&mut self, index: usize, slot: Slot) {
        assert!(buffer_bytes(slot.size) <= slot.capacity);
        self.slots[index] = slot;
    }

    pub fn back(&self) -> usize {
        self.back
    }

    fn whole(&self) -> (u32, u32) {
        self.slots[self.back].size
    }

    /// The part inside the frame.
    fn inside(&self) -> Rectangle {
        let (width, height) = self.whole();
        if !self.framed {
            return Rectangle {
                left: 0,
                top: 0,
                width,
                height,
            };
        }
        Rectangle {
            left: BORDER,
            top: TITLE,
            width: width.saturating_sub(2 * BORDER),
            height: height.saturating_sub(TITLE + BORDER),
        }
    }

    /// Where something of this size goes.
    fn middle(&self, (width, height): (u32, u32)) -> (u32, u32) {
        let inside = self.inside();
        (
            inside.left + inside.width.saturating_sub(width) / 2,
            inside.top + inside.height.saturating_sub(height) / 2,
        )
    }

    /// Starts over after the back got another size or the frame came or went.
    /// `from` is where the program's part was on the front one, if it should move
    /// along.
    pub fn lay_out(&mut self, framed: bool, from: Option<(u32, u32)>) {
        self.framed = framed;
        self.missing = None;
        self.clear_inside();
        let Some((old_left, old_top)) = from else {
            return;
        };
        let front = 1 - self.back;
        let (left, top) = self.middle(self.own);
        let ((old_width, old_height), (width, height)) = (self.slots[front].size, self.whole());
        for y in 0..self.own.1 {
            for x in 0..self.own.0 {
                let (from_x, from_y) = (old_left + x, old_top + y);
                let (to_x, to_y) = (left + x, top + y);
                if from_x < old_width && from_y < old_height && to_x < width && to_y < height {
                    let (from, to) = (
                        self.pixel(front, from_x, from_y),
                        self.pixel(self.back, to_x, to_y),
                    );
                    // SAFETY: both pixels are inside their pictures, which `set_slot`
                    // promises are mapped.
                    unsafe { to.write_volatile(from.read_volatile()) };
                }
            }
        }
    }

    /// Where the program's part is now.
    pub fn place(&self) -> (u32, u32) {
        self.middle(self.own)
    }

    /// Where the last picture is in the window.
    pub fn picture(&self) -> Rectangle {
        self.picture
    }

    pub fn clear_inside(&mut self) {
        let inside = self.inside();
        Whole(self).fill(inside, 0);
    }

    fn pixel(&self, slot: usize, x: u32, y: u32) -> *mut Color {
        let Slot { address, size, .. } = self.slots[slot];
        assert!(x < size.0 && y < size.1);
        let offset = y as usize * size.0 as usize + x as usize;
        (address as *mut Color).wrapping_add(offset)
    }

    /// Which buffer to show, and what changed on it. There is none if nothing
    /// did.
    pub fn damage(&self) -> Option<(usize, Rectangle)> {
        self.damage.map(|damage| (self.back, damage))
    }

    /// The buffer is on the screen now, and the other one is free. It must have the
    /// same size.
    pub fn swap(&mut self) {
        assert!(self.slots[0].size == self.slots[1].size);
        // Whatever was missing here is missing there too, or was drawn over.
        self.catch_up();
        self.back = 1 - self.back;
        self.missing = self.damage.take();
    }

    /// Copies what is missing from the front.
    fn catch_up(&mut self) {
        let Some(area) = self.missing.take() else {
            return;
        };
        for y in area.top..area.top + area.height {
            let from = self.row(1 - self.back, area.left, y, area.width);
            let to = self.row(self.back, area.left, y, area.width);
            for x in 0..area.width as usize {
                // SAFETY: both pixels are inside their pictures, which `set_slot`
                // promises are mapped.
                unsafe { to.add(x).write_volatile(from.add(x).read_volatile()) };
            }
        }
    }

    /// Where a part of a row starts, all of which is inside the buffer.
    fn row(&self, slot: usize, x: u32, y: u32, width: u32) -> *mut Color {
        assert!(width > 0 && x + width <= self.slots[slot].size.0);
        self.pixel(slot, x, y)
    }

    /// Shows a picture as large as possible, without changing its shape. It has the
    /// size of the program's part.
    pub fn draw_picture(&mut self, picture: &[Color]) {
        let own = self.own;
        assert!(picture.len() == own.0 as usize * own.1 as usize);
        let inside = self.inside();
        let (width, height) = fit(own, (inside.width, inside.height));
        if width == 0 || height == 0 {
            return;
        }
        let (left, top) = self.middle((width, height));
        let area = Rectangle {
            left,
            top,
            width,
            height,
        };
        // Copying what this covers would be for nothing.
        if self.missing.is_some_and(|missing| contains(area, missing)) {
            self.missing = None;
        }
        self.catch_up();
        // Of one pixel here in the picture, times 65536. Rounded down, so it stays
        // inside.
        let step = ((own.0 as usize) << 16) / width as usize;
        for y in 0..height {
            let from = (u64::from(y) * u64::from(own.1) / u64::from(height)) as usize;
            let colors = &picture[from * own.0 as usize..][..own.0 as usize];
            let row = self.row(self.back, left, top + y, width);
            for x in 0..width as usize {
                // SAFETY: the row is inside the buffer, which `set_slot` promises is
                // mapped.
                unsafe { row.add(x).write_volatile(colors[(x * step) >> 16]) };
            }
        }
        self.picture = area;
        self.add_damage(area);
    }

    pub fn draw_frame(&mut self, title: &str, look: Look) {
        if !self.framed {
            return;
        }
        let mut whole = Whole(self);
        let color = if look.active { ACTIVE } else { INACTIVE };
        let (width, height) = whole.size();
        let mut fill = |left, top, width, height, color| {
            let area = Rectangle {
                left,
                top,
                width,
                height,
            };
            whole.fill(area, color);
        };
        fill(0, 0, width, TITLE, color);
        fill(0, TITLE, BORDER, height - TITLE, color);
        fill(width - BORDER, TITLE, BORDER, height - TITLE, color);
        fill(0, height - BORDER, width, BORDER, color);
        let mut buttons = close_button(width);
        if look.can_maximize {
            buttons = maximize_button(width);
            // A small window.
            let (left, top) = (buttons + (TITLE - ICON) / 2, (TITLE - ICON) / 2);
            fill(left, top, ICON, ICON, TITLE_TEXT);
            fill(left + 1, top + 2, ICON - 2, ICON - 3, color);
        }
        let top = (TITLE - CHARACTER.1) / 2;
        let mut write = |left, character| {
            draw_character(&mut whole, (left, top), character, TITLE_TEXT, color);
        };
        let room = (buttons / CHARACTER.0).saturating_sub(1) as usize;
        for (left, character) in (CHARACTER.0..)
            .step_by(CHARACTER.0 as usize)
            .zip(title.bytes().take(room))
        {
            write(left, character);
        }
        write(close_button(width) + (TITLE - CHARACTER.0) / 2, b'x');
    }

    /// What is at a place in the window.
    pub fn part(&self, x: i32, y: i32, look: Look) -> Part {
        if !self.framed {
            return Part::Other;
        }
        let (width, height) = self.whole();
        let is_title = (0..TITLE as i32).contains(&y);
        if is_title && x >= close_button(width) as i32 {
            return Part::Close;
        }
        if is_title && look.can_maximize && x >= maximize_button(width) as i32 {
            return Part::Maximize;
        }
        if look.can_resize {
            let edges = edges((x, y), (width as i32, height as i32));
            if edges != 0 {
                return Part::Edge(edges);
            }
        }
        if is_title { Part::Title } else { Part::Other }
    }

    fn add_damage(&mut self, area: Rectangle) {
        let (width, height) = self.whole();
        let right = area.left.saturating_add(area.width).min(width);
        let bottom = area.top.saturating_add(area.height).min(height);
        if area.left >= right || area.top >= bottom {
            return;
        }
        let old = self.damage.unwrap_or(area);
        let (left, top) = (old.left.min(area.left), old.top.min(area.top));
        self.damage = Some(Rectangle {
            left,
            top,
            width: right.max((old.left + old.width).min(width)) - left,
            height: bottom.max((old.top + old.height).min(height)) - top,
        });
    }
}

/// Where the close button starts. It goes up to the right edge.
fn close_button(width: u32) -> u32 {
    width.saturating_sub(TITLE)
}

/// Where the button to maximize starts. It goes up to the close button.
fn maximize_button(width: u32) -> u32 {
    width.saturating_sub(2 * TITLE)
}

/// Which edges someone means who clicks here, as bits.
fn edges((x, y): (i32, i32), (width, height): (i32, i32)) -> u32 {
    let from_edges = [
        (y, edge::TOP),
        (height - 1 - y, edge::BOTTOM),
        (x, edge::LEFT),
        (width - 1 - x, edge::RIGHT),
    ];
    if from_edges.iter().all(|(distance, _)| *distance >= EDGE) {
        return 0;
    }
    // Close to one of them, a second one is easier to reach.
    let near = from_edges.iter().filter(|(distance, _)| *distance < CORNER);
    near.fold(0, |all, (_, number)| all | number)
}

/// The largest size with the shape of `size` that fits in `room`.
fn fit(size: (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let [width, height, most_x, most_y] = [size.0, size.1, room.0, room.1].map(u64::from);
    if most_x * height <= most_y * width {
        (room.0, (most_x * height / width) as u32)
    } else {
        ((most_y * width / height) as u32, room.1)
    }
}

fn contains(outer: Rectangle, inner: Rectangle) -> bool {
    inner.left >= outer.left
        && inner.top >= outer.top
        && inner.left + inner.width <= outer.left + outer.width
        && inner.top + inner.height <= outer.top + outer.height
}

/// The part of a window that belongs to the program.
impl Canvas for Buffers {
    fn size(&self) -> (u32, u32) {
        self.own
    }

    fn set(&mut self, x: u32, y: u32, color: Color) {
        assert!(x < self.own.0 && y < self.own.1);
        let (left, top) = self.place();
        let (width, height) = self.whole();
        // The window can be too small for all of it.
        if left + x < width && top + y < height {
            Whole(self).set(left + x, top + y, color);
        }
    }

    fn changed(&mut self, area: Rectangle) {
        let (left, top) = self.place();
        self.add_damage(Rectangle {
            left: area.left.saturating_add(left),
            top: area.top.saturating_add(top),
            width: area.width.min(self.own.0),
            height: area.height.min(self.own.1),
        });
    }
}

/// All of the window.
struct Whole<'a>(&'a mut Buffers);

impl Canvas for Whole<'_> {
    fn size(&self) -> (u32, u32) {
        self.0.whole()
    }

    fn set(&mut self, x: u32, y: u32, color: Color) {
        self.0.catch_up();
        // SAFETY: the pixel is inside its picture, which `Buffers::set_slot` promises
        // is mapped.
        unsafe { self.0.pixel(self.0.back, x, y).write_volatile(color) };
    }

    fn changed(&mut self, area: Rectangle) {
        self.0.add_damage(area);
    }
}
