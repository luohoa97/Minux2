//! Reads a line from the keyboard, with a history.

use abi::Error;
use rt::{
    display::Display,
    keyboard::{Key, Keyboard},
    text,
};

const MAX_LINE: usize = 256;
const MAX_HISTORY: usize = 16;

/// ASCII only.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Line {
    bytes: [u8; MAX_LINE],
    length: usize,
}

impl Line {
    const EMPTY: Self = Self {
        bytes: [0; MAX_LINE],
        length: 0,
    };

    fn text(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    /// Returns whether there was room.
    fn insert(&mut self, at: usize, byte: u8) -> bool {
        if self.length == MAX_LINE {
            return false;
        }
        self.bytes.copy_within(at..self.length, at + 1);
        self.bytes[at] = byte;
        self.length += 1;
        true
    }

    fn remove(&mut self, at: usize) {
        self.bytes.copy_within(at + 1..self.length, at);
        self.length -= 1;
        // So that equal lines compare equal.
        self.bytes[self.length] = 0;
    }
}

pub struct Editor {
    line: Line,
    /// Where the next character goes.
    cursor: usize,
    /// Older lines first.
    history: [Line; MAX_HISTORY],
    count: usize,
}

impl Editor {
    pub const fn new() -> Self {
        Self {
            line: Line::EMPTY,
            cursor: 0,
            history: [Line::EMPTY; MAX_HISTORY],
            count: 0,
        }
    }

    /// Lets the user edit a line until enter. After control and C, it's empty.
    pub fn read_line(&mut self, display: Display, keyboard: Keyboard) -> Result<&str, Error> {
        self.line = Line::EMPTY;
        self.cursor = 0;
        // Which line of the history is shown. The new one comes after them, and
        // waits in `draft` meanwhile.
        let mut shown = self.count;
        let mut draft = Line::EMPTY;
        loop {
            let key = keyboard.read()?;
            match key {
                Key::ENTER => break,
                Key::INTERRUPT => {
                    self.move_to(display, self.line.length)?;
                    display.print("^C")?;
                    self.line = Line::EMPTY;
                    break;
                }
                Key::LEFT => self.move_to(display, self.cursor.saturating_sub(1))?,
                Key::RIGHT => self.move_to(display, self.line.length.min(self.cursor + 1))?,
                Key::HOME => self.move_to(display, 0)?,
                Key::END => self.move_to(display, self.line.length)?,
                Key::UP | Key::DOWN => {
                    let next = if key == Key::UP {
                        shown.checked_sub(1)
                    } else {
                        Some(shown + 1).filter(|next| *next <= self.count)
                    };
                    let Some(next) = next else { continue };
                    if shown == self.count {
                        draft = self.line;
                    }
                    shown = next;
                    let line = self.history[..self.count].get(shown);
                    self.replace(display, *line.unwrap_or(&draft))?;
                }
                Key::BACKSPACE if self.cursor > 0 => {
                    self.move_to(display, self.cursor - 1)?;
                    self.remove(display)?;
                }
                Key::DELETE if self.cursor < self.line.length => self.remove(display)?,
                _ => {
                    if let Some(byte) = key.character()
                        && self.line.insert(self.cursor, byte)
                    {
                        self.draw_rest(display, 0, self.cursor + 1)?;
                    }
                }
            }
        }
        self.move_to(display, self.line.length)?;
        display.print("\n")?;
        self.remember();
        Ok(str::from_utf8(self.line.text()).expect("it's ASCII"))
    }

    fn remember(&mut self) {
        let blank = self.line.text().iter().all(|b| *b == b' ');
        let last = self.history[..self.count].last();
        if blank || last == Some(&self.line) {
            return;
        }
        if self.count == MAX_HISTORY {
            self.history.rotate_left(1);
            self.count -= 1;
        }
        self.history[self.count] = self.line;
        self.count += 1;
    }

    fn remove(&mut self, display: Display) -> Result<(), Error> {
        self.line.remove(self.cursor);
        self.draw_rest(display, 1, self.cursor)
    }

    fn replace(&mut self, display: Display, line: Line) -> Result<(), Error> {
        let old = self.line.length;
        self.move_to(display, 0)?;
        self.line = line;
        self.draw_rest(display, old.saturating_sub(line.length), line.length)
    }

    /// Draws everything from the cursor on, and spaces over what was there
    /// before. Then puts the cursor somewhere.
    fn draw_rest(&mut self, display: Display, spaces: usize, cursor: usize) -> Result<(), Error> {
        text::write_all(display.0, &self.line.text()[self.cursor..])?;
        text::write_all(display.0, &[b' '; MAX_LINE][..spaces])?;
        go_back(display, self.line.length + spaces - cursor)?;
        self.cursor = cursor;
        Ok(())
    }

    fn move_to(&mut self, display: Display, cursor: usize) -> Result<(), Error> {
        if cursor > self.cursor {
            // Printing the characters again moves past them.
            text::write_all(display.0, &self.line.text()[self.cursor..cursor])?;
        } else {
            go_back(display, self.cursor - cursor)?;
        }
        self.cursor = cursor;
        Ok(())
    }
}

fn go_back(display: Display, count: usize) -> Result<(), Error> {
    text::write_all(display.0, &[0x08; MAX_LINE][..count])
}
