//! Reads a line from the keyboard, with a history.

use abi::Error;
use rt::keyboard::Key;
use window::Terminal;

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
    /// Returns nothing if someone closed the window. Calls `wake` when a window's
    /// notification got other bits.
    pub fn read_line(
        &mut self,
        terminal: &mut Terminal,
        mut wake: impl FnMut(&mut Terminal) -> Result<(), Error>,
    ) -> Result<Option<&str>, Error> {
        self.line = Line::EMPTY;
        self.cursor = 0;
        // Which line of the history is shown. The new one comes after them, and
        // waits in `draft` meanwhile.
        let mut shown = self.count;
        let mut draft = Line::EMPTY;
        loop {
            let Some(key) = terminal.read_or_wake()? else {
                wake(terminal)?;
                continue;
            };
            match key {
                Key::CLOSE => return Ok(None),
                Key::ENTER => break,
                Key::INTERRUPT => {
                    self.move_to(terminal, self.line.length)?;
                    terminal.print("^C")?;
                    self.line = Line::EMPTY;
                    break;
                }
                Key::LEFT => self.move_to(terminal, self.cursor.saturating_sub(1))?,
                Key::RIGHT => self.move_to(terminal, self.line.length.min(self.cursor + 1))?,
                Key::HOME => self.move_to(terminal, 0)?,
                Key::END => self.move_to(terminal, self.line.length)?,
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
                    self.replace(terminal, *line.unwrap_or(&draft))?;
                }
                Key::BACKSPACE if self.cursor > 0 => {
                    self.move_to(terminal, self.cursor - 1)?;
                    self.remove(terminal)?;
                }
                Key::DELETE if self.cursor < self.line.length => self.remove(terminal)?,
                _ => {
                    if let Some(byte) = key.character()
                        && self.line.insert(self.cursor, byte)
                    {
                        self.draw_rest(terminal, 0, self.cursor + 1)?;
                    }
                }
            }
        }
        self.move_to(terminal, self.line.length)?;
        terminal.print("\n")?;
        self.remember();
        let line = str::from_utf8(self.line.text()).expect("it's ASCII");
        Ok(Some(line))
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

    fn remove(&mut self, terminal: &mut Terminal) -> Result<(), Error> {
        self.line.remove(self.cursor);
        self.draw_rest(terminal, 1, self.cursor)
    }

    fn replace(&mut self, terminal: &mut Terminal, line: Line) -> Result<(), Error> {
        let old = self.line.length;
        self.move_to(terminal, 0)?;
        self.line = line;
        self.draw_rest(terminal, old.saturating_sub(line.length), line.length)
    }

    /// Draws everything from the cursor on, and spaces over what was there
    /// before. Then puts the cursor somewhere.
    fn draw_rest(
        &mut self,
        terminal: &mut Terminal,
        spaces: usize,
        cursor: usize,
    ) -> Result<(), Error> {
        terminal.write(&self.line.text()[self.cursor..])?;
        terminal.write(&[b' '; MAX_LINE][..spaces])?;
        go_back(terminal, self.line.length + spaces - cursor)?;
        self.cursor = cursor;
        Ok(())
    }

    fn move_to(&mut self, terminal: &mut Terminal, cursor: usize) -> Result<(), Error> {
        if cursor > self.cursor {
            // Printing the characters again moves past them.
            terminal.write(&self.line.text()[self.cursor..cursor])?;
        } else {
            go_back(terminal, self.cursor - cursor)?;
        }
        self.cursor = cursor;
        Ok(())
    }
}

fn go_back(terminal: &mut Terminal, count: usize) -> Result<(), Error> {
    terminal.write(&[0x08; MAX_LINE][..count])
}
