//! Text on the screen, in a grid of characters.

use crate::pixels::Pixels;
use rt::display::{CHARACTER, Color, Rectangle};

/// Terminus, by Dimitar Toshkov Zhekov. See `font/OFL.txt`.
static FONT: &[u8] = include_bytes!("../font/ter-u16n.psf");
const FONT_HEADER: usize = 32;
const GLYPH: usize = 16;

const WIDTH: u32 = CHARACTER.0;
const HEIGHT: u32 = CHARACTER.1;
const _: () = assert!(HEIGHT as usize == GLYPH);
/// More than fit on a full HD screen. Larger ones leave the rest black.
const MAX_COLUMNS: usize = 240;
const MAX_ROWS: usize = 68;

const TEXT: Color = 0xd0_d0_d0;
const BACKGROUND: Color = 0;

/// Stands for a character that something was drawn over.
const COVERED: u8 = 0;
/// What characters outside ASCII turn into.
const UNKNOWN: u8 = b'?';

pub struct Console {
    pixels: Pixels,
    /// What is on the screen.
    cells: [[u8; MAX_COLUMNS]; MAX_ROWS],
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    cursor: bool,
}

impl Console {
    pub fn new(pixels: Pixels) -> Self {
        let mut console = Self {
            cells: [[b' '; MAX_COLUMNS]; MAX_ROWS],
            columns: MAX_COLUMNS.min((pixels.width / WIDTH) as usize),
            rows: MAX_ROWS.min((pixels.height / HEIGHT) as usize),
            column: 0,
            row: 0,
            cursor: true,
            pixels,
        };
        assert!(console.columns > 0 && console.rows > 0);
        console.clear();
        console
    }

    pub fn size(&self) -> [u32; 2] {
        [self.pixels.width, self.pixels.height]
    }

    pub fn clear(&mut self) {
        let everything = Rectangle {
            left: 0,
            top: 0,
            width: self.pixels.width,
            height: self.pixels.height,
        };
        self.pixels.fill(everything, BACKGROUND);
        self.cells = [[b' '; MAX_COLUMNS]; MAX_ROWS];
        (self.column, self.row) = (0, 0);
        self.draw_cursor();
    }

    pub fn show_cursor(&mut self, show: bool) {
        self.erase_cursor();
        self.cursor = show;
        self.draw_cursor();
    }

    /// Fails if there is no such place.
    pub fn move_cursor(&mut self, column: u64, row: u64) -> Option<()> {
        let within = |n: u64, limit| usize::try_from(n).ok().filter(|n| *n < limit);
        let (column, row) = (within(column, self.columns)?, within(row, self.rows)?);
        self.erase_cursor();
        (self.column, self.row) = (column, row);
        self.draw_cursor();
        Some(())
    }

    pub fn fill(&mut self, area: Rectangle, color: Color) {
        self.pixels.fill(area, color);
        let covered = |start: u32, length: u32, size: u32, limit: usize| {
            let end = start.saturating_add(length).div_ceil(size) as usize;
            (start / size) as usize..end.min(limit)
        };
        for row in covered(area.top, area.height, HEIGHT, self.rows) {
            for column in covered(area.left, area.width, WIDTH, self.columns) {
                self.cells[row][column] = COVERED;
            }
        }
    }

    pub fn print(&mut self, text: &[u8]) {
        self.erase_cursor();
        for &byte in text {
            self.print_byte(byte);
        }
        self.draw_cursor();
    }

    fn print_byte(&mut self, byte: u8) {
        match byte {
            b'\n' => self.next_line(),
            b'\r' => self.column = 0,
            0x08 if self.column > 0 => self.column -= 1,
            0x08 if self.row > 0 => (self.column, self.row) = (self.columns - 1, self.row - 1),
            0x08 => {}
            _ => {
                // Only now, so that a full line doesn't leave an empty one.
                if self.column == self.columns {
                    self.next_line();
                }
                let printable = matches!(byte, b' '..=b'~');
                self.put(
                    self.column,
                    self.row,
                    if printable { byte } else { UNKNOWN },
                );
                self.column += 1;
            }
        }
    }

    fn next_line(&mut self) {
        self.column = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            return;
        }
        for row in 0..self.rows {
            for column in 0..self.columns {
                let below = if row + 1 < self.rows {
                    self.cells[row + 1][column]
                } else {
                    b' '
                };
                // Pixels that were drawn don't move along.
                self.put(column, row, if below == COVERED { b' ' } else { below });
            }
        }
    }

    /// Puts a character on the screen, unless it's already there.
    fn put(&mut self, column: usize, row: usize, byte: u8) {
        if self.cells[row][column] != byte {
            self.cells[row][column] = byte;
            self.draw(column, row, false);
        }
    }

    fn erase_cursor(&mut self) {
        if self.cursor && self.column < self.columns {
            self.draw(self.column, self.row, false);
        }
    }

    fn draw_cursor(&mut self) {
        if self.cursor && self.column < self.columns {
            self.draw(self.column, self.row, true);
        }
    }

    fn draw(&mut self, column: usize, row: usize, underline: bool) {
        // The font starts with the space, as its glyph 1.
        let glyph = self.cells[row][column].max(b' ') - b' ' + 1;
        let start = FONT_HEADER + usize::from(glyph) * GLYPH;
        for (y, bits) in (0..).zip(&FONT[start..start + GLYPH]) {
            let bits = if underline && y >= HEIGHT - 2 {
                0xff
            } else {
                *bits
            };
            for x in 0..WIDTH {
                let color = if bits & 0x80 >> x != 0 {
                    TEXT
                } else {
                    BACKGROUND
                };
                let (left, top) = (column as u32 * WIDTH, row as u32 * HEIGHT);
                self.pixels.set(left + x, top + y, color);
            }
        }
    }
}
