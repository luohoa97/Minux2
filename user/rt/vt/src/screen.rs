//! What a terminal shows: a grid of characters with colors, and a cursor.

use crate::parser::{Action, Code, Parser};
use core::ops::Range;

/// Red, green and blue, each 8 bits, with blue in the lowest.
type Color = u32;

pub const TEXT: Color = 0xd0_d0_d0;
pub const BACKGROUND: Color = 0;

/// The first 16 colors: dark ones, and then the bright ones.
const PALETTE: [Color; 16] = [
    0x00_00_00, 0xcc_40_40, 0x3c_b0_43, 0xc4_a0_00, 0x40_70_d0, 0xa0_50_b0, 0x20_a0_a8, 0xd0_d0_d0,
    0x68_70_78, 0xff_60_60, 0x70_e0_70, 0xff_e0_50, 0x70_a0_ff, 0xe0_80_f0, 0x50_e0_e8, 0xff_ff_ff,
];

const TAB: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub character: char,
    pub text: Color,
    pub background: Color,
    pub underline: bool,
}

impl Cell {
    pub const EMPTY: Self = Self {
        character: ' ',
        text: TEXT,
        background: BACKGROUND,
        underline: false,
    };
}

pub type Grid<const COLUMNS: usize, const ROWS: usize> = [[Cell; COLUMNS]; ROWS];

/// How new characters look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Style {
    text: Option<Color>,
    /// Whether the text has one of the first 8 colors, which bold makes bright.
    dark: Option<u8>,
    background: Option<Color>,
    bold: bool,
    underline: bool,
    reverse: bool,
}

impl Style {
    const PLAIN: Self = Self {
        text: None,
        dark: None,
        background: None,
        bold: false,
        underline: false,
        reverse: false,
    };

    fn cell(self, character: char) -> Cell {
        let bright = self.dark.filter(|_| self.bold);
        let bright = bright.map(|dark| PALETTE[usize::from(dark) + 8]);
        let plain = if self.bold { PALETTE[15] } else { TEXT };
        let mut text = bright.or(self.text).unwrap_or(plain);
        let mut background = self.background.unwrap_or(BACKGROUND);
        if self.reverse {
            core::mem::swap(&mut text, &mut background);
        }
        Cell {
            character,
            text,
            background,
            underline: self.underline,
        }
    }

    /// What clearing leaves behind has only the background.
    fn blank(self) -> Cell {
        Cell {
            background: self.background.unwrap_or(BACKGROUND),
            ..Cell::EMPTY
        }
    }

    fn change(&mut self, numbers: &[u16]) {
        let mut rest = numbers.iter().copied();
        while let Some(number) = rest.next() {
            let basic = |first| (number - first) as u8;
            match number {
                0 => *self = Self::PLAIN,
                1 => self.bold = true,
                4 => self.underline = true,
                7 => self.reverse = true,
                22 => self.bold = false,
                24 => self.underline = false,
                27 => self.reverse = false,
                30..=37 => self.set_text(Some(basic(30))),
                38 => {
                    if let Some(color) = extended(&mut rest) {
                        (self.text, self.dark) = (Some(color), None);
                    }
                }
                39 => self.set_text(None),
                40..=47 => self.background = Some(PALETTE[usize::from(basic(40))]),
                48 => self.background = extended(&mut rest).or(self.background),
                49 => self.background = None,
                90..=97 => self.set_text(Some(basic(90) + 8)),
                100..=107 => self.background = Some(PALETTE[usize::from(basic(100)) + 8]),
                _ => {}
            }
        }
    }

    fn set_text(&mut self, number: Option<u8>) {
        self.text = number.map(|n| PALETTE[usize::from(n)]);
        self.dark = number.filter(|n| *n < 8);
    }
}

/// A color as 5 and its number, or as 2 and its three parts.
fn extended(rest: &mut impl Iterator<Item = u16>) -> Option<Color> {
    match rest.next()? {
        5 => Some(match u32::from(rest.next()?.min(255)) {
            n @ 0..16 => PALETTE[n as usize],
            n @ 16..232 => {
                let part = |n| if n == 0 { 0 } else { 55 + 40 * n };
                let n = n - 16;
                part(n / 36) << 16 | part(n / 6 % 6) << 8 | part(n % 6)
            }
            n => (8 + 10 * (n - 232)) * 0x01_01_01,
        }),
        2 => {
            let mut part = || Some(u32::from(rest.next()?.min(255)));
            Some(part()? << 16 | part()? << 8 | part()?)
        }
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Cursor {
    column: usize,
    row: usize,
    /// The last column was just filled. Only the next character goes to a new
    /// line, so that a full line doesn't leave an empty one.
    wraps: bool,
    style: Style,
}

impl Cursor {
    const START: Self = Self {
        column: 0,
        row: 0,
        wraps: false,
        style: Style::PLAIN,
    };
}

/// Room for `COLUMNS` and `ROWS`. How many of them it uses can be less.
pub struct Screen<const COLUMNS: usize, const ROWS: usize> {
    cells: Grid<COLUMNS, ROWS>,
    /// The other of the two screens. Programs like editors use a second one, and
    /// leave the first as it was.
    other: Grid<COLUMNS, ROWS>,
    columns: usize,
    rows: usize,
    cursor: Cursor,
    saved: Cursor,
    /// Where the cursor was before the second screen, if that is on.
    before: Option<Cursor>,
    /// The rows that scroll.
    region: Range<usize>,
    parser: Parser,
    /// For a program that wants it again.
    last: char,
    shows_cursor: bool,
    wrapping: bool,
    application: bool,
    changed: [bool; ROWS],
}

impl<const COLUMNS: usize, const ROWS: usize> Screen<COLUMNS, ROWS> {
    /// Uses everything at first.
    pub const fn new() -> Self {
        Self {
            cells: [[Cell::EMPTY; COLUMNS]; ROWS],
            other: [[Cell::EMPTY; COLUMNS]; ROWS],
            columns: COLUMNS,
            rows: ROWS,
            cursor: Cursor::START,
            saved: Cursor::START,
            before: None,
            region: 0..ROWS,
            parser: Parser::new(),
            last: ' ',
            shows_cursor: true,
            wrapping: true,
            application: false,
            changed: [true; ROWS],
        }
    }

    /// Uses less than there is room for, but at least one column and one row.
    pub fn set_size(&mut self, columns: usize, rows: usize) {
        self.columns = columns.clamp(1, COLUMNS);
        self.rows = rows.clamp(1, ROWS);
        self.region = 0..self.rows;
        for cursor in [&mut self.cursor, &mut self.saved] {
            cursor.column = cursor.column.min(self.columns - 1);
            cursor.row = cursor.row.min(self.rows - 1);
        }
        self.changed = [true; ROWS];
    }

    /// Columns and rows.
    pub fn size(&self) -> (usize, usize) {
        (self.columns, self.rows)
    }

    pub fn row(&self, row: usize) -> &[Cell] {
        &self.cells[row][..self.columns]
    }

    /// Where the cursor is, as a column and a row, unless it's hidden.
    pub fn cursor(&self) -> Option<(usize, usize)> {
        self.shows_cursor
            .then_some((self.cursor.column, self.cursor.row))
    }

    /// Whether a row changed since the last time someone asked.
    pub fn take_changed(&mut self, row: usize) -> bool {
        core::mem::take(&mut self.changed[row])
    }

    /// For [`crate::Key::encode`].
    pub fn application_keys(&self) -> bool {
        self.application
    }

    /// Shows what a program wrote. Some codes are questions. `answer` gets the
    /// answers, which go to the program as if someone had typed them.
    pub fn write(&mut self, text: &[u8], answer: &mut impl FnMut(&[u8])) {
        for &byte in text {
            match self.parser.push(byte) {
                None => {}
                Some(Action::Print(character)) => self.print(character),
                Some(Action::Control(byte)) => self.control(byte),
                Some(Action::Escape(byte)) => self.escape(byte),
                Some(Action::Code(code, letter)) => self.code(&code, letter, answer),
            }
        }
    }

    fn print(&mut self, character: char) {
        self.last = character;
        if self.cursor.wraps {
            self.cursor.column = 0;
            self.line_feed();
        }
        let cell = self.cursor.style.cell(character);
        let (column, row) = (self.cursor.column, self.cursor.row);
        self.cells[row][column] = cell;
        self.changed[row] = true;
        if column + 1 < self.columns {
            self.cursor.column += 1;
        } else {
            self.cursor.wraps = self.wrapping;
        }
    }

    fn control(&mut self, byte: u8) {
        match byte {
            0x08 => self.move_to(self.cursor.column.saturating_sub(1), self.cursor.row),
            b'\t' => {
                let next = (self.cursor.column / TAB + 1) * TAB;
                self.move_to(next, self.cursor.row);
            }
            // Programs here only send a line feed where a line ends.
            b'\n' | 0x0b | 0x0c => {
                self.cursor.column = 0;
                self.line_feed();
            }
            b'\r' => self.move_to(0, self.cursor.row),
            _ => {}
        }
    }

    fn escape(&mut self, byte: u8) {
        match byte {
            b'7' => self.saved = self.cursor,
            b'8' => self.cursor = self.saved,
            b'D' => self.line_feed(),
            b'E' => self.control(b'\n'),
            b'M' => {
                self.cursor.wraps = false;
                if self.cursor.row == self.region.start {
                    self.scroll_down(self.region.clone(), 1);
                } else {
                    self.cursor.row = self.cursor.row.saturating_sub(1);
                }
            }
            b'c' => {
                let (columns, rows) = self.size();
                for row in self.cells.iter_mut().chain(&mut self.other) {
                    row.fill(Cell::EMPTY);
                }
                (self.cursor, self.saved) = (Cursor::START, Cursor::START);
                (self.before, self.application) = (None, false);
                (self.shows_cursor, self.wrapping) = (true, true);
                self.set_size(columns, rows);
            }
            _ => {}
        }
    }

    fn code(&mut self, code: &Code, letter: u8, answer: &mut impl FnMut(&[u8])) {
        if code.unusual {
            return;
        }
        let Cursor { column, row, .. } = self.cursor;
        let count = code.at_least_one(0);
        match (code.private, letter) {
            (b'?', b'h' | b'l') => {
                for &mode in code.numbers() {
                    self.set_mode(mode, letter == b'h');
                }
            }
            (0, b'A') => self.move_to(column, row.saturating_sub(count).max(self.top(row))),
            (0, b'B' | b'e') => self.move_to(column, (row + count).min(self.bottom(row))),
            (0, b'C' | b'a') => self.move_to(column + count, row),
            (0, b'D') => self.move_to(column.saturating_sub(count), row),
            (0, b'E') => self.move_to(0, (row + count).min(self.bottom(row))),
            (0, b'F') => self.move_to(0, row.saturating_sub(count).max(self.top(row))),
            (0, b'G' | b'`') => self.move_to(count - 1, row),
            (0, b'd') => self.move_to(column, count - 1),
            (0, b'H' | b'f') => self.move_to(code.at_least_one(1) - 1, count - 1),
            (0, b'J') => match code.number(0) {
                0 => {
                    self.clear(row, column..self.columns);
                    self.clear_rows(row + 1..self.rows);
                }
                1 => {
                    self.clear_rows(0..row);
                    self.clear(row, 0..column + 1);
                }
                2 => self.clear_rows(0..self.rows),
                _ => {}
            },
            (0, b'K') => match code.number(0) {
                0 => self.clear(row, column..self.columns),
                1 => self.clear(row, 0..column + 1),
                2 => self.clear(row, 0..self.columns),
                _ => {}
            },
            (0, b'L' | b'M') if self.region.contains(&row) => {
                let rows = row..self.region.end;
                if letter == b'L' {
                    self.scroll_down(rows, count);
                } else {
                    self.scroll_up(rows, count);
                }
                self.move_to(0, row);
            }
            (0, b'Z') => {
                let stop = column.div_ceil(TAB).saturating_sub(count);
                self.move_to(stop * TAB, row);
            }
            // More would only fill the screen again.
            (0, b'b') => {
                for _ in 0..count.min(self.columns * self.rows) {
                    self.print(self.last);
                }
            }
            (0, b'S') => self.scroll_up(self.region.clone(), count),
            (0, b'T') => self.scroll_down(self.region.clone(), count),
            (0, b'@') => {
                let count = count.min(self.columns - column);
                self.cells[row].copy_within(column..self.columns - count, column + count);
                self.clear(row, column..column + count);
            }
            (0, b'P') => {
                let count = count.min(self.columns - column);
                self.cells[row].copy_within(column + count..self.columns, column);
                self.clear(row, self.columns - count..self.columns);
            }
            (0, b'X') => {
                let end = (column + count).min(self.columns);
                self.clear(row, column..end);
            }
            (0, b'm') => self.cursor.style.change(code.numbers()),
            (0, b'r') => {
                let end = match code.number(1) {
                    0 => self.rows,
                    end => self.rows.min(end.into()),
                };
                if count < end {
                    self.region = count - 1..end;
                    self.move_to(0, 0);
                }
            }
            (0, b's') => self.saved = self.cursor,
            (0, b'u') => self.cursor = self.saved,
            (0, b'n') => match code.number(0) {
                5 => answer(b"\x1b[0n"),
                6 => {
                    let mut text = Position::new();
                    text.push(b"\x1b[");
                    text.push_number(row + 1);
                    text.push(b";");
                    text.push_number(column + 1);
                    text.push(b"R");
                    answer(text.bytes());
                }
                _ => {}
            },
            // A VT100 that has colors.
            (0, b'c') if code.number(0) == 0 => answer(b"\x1b[?62;22c"),
            _ => {}
        }
    }

    fn set_mode(&mut self, mode: u16, on: bool) {
        match mode {
            1 => self.application = on,
            7 => self.wrapping = on,
            25 => self.shows_cursor = on,
            47 | 1047 | 1049 if on != self.before.is_some() => {
                core::mem::swap(&mut self.cells, &mut self.other);
                self.changed = [true; ROWS];
                match self.before.take() {
                    Some(before) => self.cursor = before,
                    None => {
                        self.before = Some(self.cursor);
                        self.clear_rows(0..self.rows);
                    }
                }
            }
            _ => {}
        }
    }

    /// Goes there, or as far as possible.
    fn move_to(&mut self, column: usize, row: usize) {
        self.cursor.column = column.min(self.columns - 1);
        self.cursor.row = row.min(self.rows - 1);
        self.cursor.wraps = false;
    }

    /// How far up the cursor can go from a row. The scrolling rows hold it.
    fn top(&self, row: usize) -> usize {
        if row >= self.region.start {
            self.region.start
        } else {
            0
        }
    }

    fn bottom(&self, row: usize) -> usize {
        if row < self.region.end {
            self.region.end - 1
        } else {
            self.rows - 1
        }
    }

    /// One row down in the same column.
    fn line_feed(&mut self) {
        self.cursor.wraps = false;
        if self.cursor.row + 1 == self.region.end {
            self.scroll_up(self.region.clone(), 1);
        } else if self.cursor.row + 1 < self.rows {
            self.cursor.row += 1;
        }
    }

    fn scroll_up(&mut self, rows: Range<usize>, count: usize) {
        let count = count.min(rows.len());
        self.cells
            .copy_within(rows.start + count..rows.end, rows.start);
        self.changed[rows.clone()].fill(true);
        self.clear_rows(rows.end - count..rows.end);
    }

    fn scroll_down(&mut self, rows: Range<usize>, count: usize) {
        let count = count.min(rows.len());
        self.cells
            .copy_within(rows.start..rows.end - count, rows.start + count);
        self.changed[rows.clone()].fill(true);
        self.clear_rows(rows.start..rows.start + count);
    }

    fn clear_rows(&mut self, rows: Range<usize>) {
        for row in rows {
            self.clear(row, 0..self.columns);
        }
    }

    fn clear(&mut self, row: usize, columns: Range<usize>) {
        self.cells[row][columns].fill(self.cursor.style.blank());
        self.changed[row] = true;
    }
}

impl<const COLUMNS: usize, const ROWS: usize> Default for Screen<COLUMNS, ROWS> {
    fn default() -> Self {
        Self::new()
    }
}

/// Text for the answer about the cursor.
struct Position {
    bytes: [u8; 16],
    length: usize,
}

impl Position {
    fn new() -> Self {
        Self {
            bytes: [0; 16],
            length: 0,
        }
    }

    fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    fn push(&mut self, text: &[u8]) {
        self.bytes[self.length..self.length + text.len()].copy_from_slice(text);
        self.length += text.len();
    }

    /// Screens have fewer than 10000 rows and columns.
    fn push_number(&mut self, number: usize) {
        let mut unit = 1000;
        while unit > 0 {
            if number >= unit || unit == 1 {
                self.push(&[b'0' + (number / unit % 10) as u8]);
            }
            unit /= 10;
        }
    }
}
