//! Turns characters into pixels.

use rt::{
    console::{Canvas, draw_character},
    display::{CHARACTER, Rectangle},
};
use vt::{Cell, Grid, Screen};

/// More than fit on a full HD screen. Larger ones leave the rest black.
pub const MAX_COLUMNS: usize = 240;
pub const MAX_ROWS: usize = 68;

const UNDERLINE: u32 = 2;

/// What is on the canvas, so that only what is new gets drawn.
pub struct Picture {
    cells: Grid<MAX_COLUMNS, MAX_ROWS>,
    cursor_row: usize,
}

impl Picture {
    /// For an empty canvas.
    pub const fn new() -> Self {
        Self {
            cells: [[Cell::EMPTY; MAX_COLUMNS]; MAX_ROWS],
            cursor_row: 0,
        }
    }

    pub fn draw(&mut self, screen: &mut Screen<MAX_COLUMNS, MAX_ROWS>, canvas: &mut impl Canvas) {
        let cursor = screen.cursor();
        let cursor_row = cursor.map_or(self.cursor_row, |(_, row)| row);
        let (_, rows) = screen.size();
        for row in 0..rows {
            let changed = screen.take_changed(row);
            if !changed && row != cursor_row && row != self.cursor_row {
                continue;
            }
            for (column, cell) in screen.row(row).iter().enumerate() {
                let mut cell = *cell;
                if cursor == Some((column, row)) {
                    cell.underline = !cell.underline;
                }
                if self.cells[row][column] != cell {
                    self.cells[row][column] = cell;
                    draw_cell(canvas, column, row, cell);
                }
            }
        }
        self.cursor_row = cursor_row;
    }
}

fn draw_cell(canvas: &mut impl Canvas, column: usize, row: usize, cell: Cell) {
    let (width, height) = CHARACTER;
    let (left, top) = (column as u32 * width, row as u32 * height);
    // The font only has ASCII.
    let character = u8::try_from(cell.character).ok();
    let character = character.filter(|c| matches!(c, b' '..=b'~'));
    let place = (left, top);
    draw_character(
        canvas,
        place,
        character.unwrap_or(b'?'),
        cell.text,
        cell.background,
    );
    if cell.underline {
        let line = Rectangle {
            left,
            top: top + height - UNDERLINE,
            width,
            height: UNDERLINE,
        };
        canvas.fill(line, cell.text);
    }
}
