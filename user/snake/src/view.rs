//! Draws the game: as squares in a window, or with colored spaces in a terminal.

use crate::{FIELD, HEIGHT, WALL, WIDTH};
use abi::{Error, kind};
use rt::{
    Endpoint, Notification,
    display::{CHARACTER, Color, Rectangle},
    keyboard::Key,
    line,
    object::make,
    shell::{CONSOLE, MEMORY},
    start::capability,
    terminal::Terminal,
};
use snake_game::Point;
use window::Window;

/// The text needs 70 columns.
const WINDOW_SIZE: (u32, u32) = (560, 392);
/// Around the field, in pixels.
const WALL_WIDTH: u32 = 4;
/// Between the squares.
const GAP: u32 = 1;
/// The row of text with the score, and how much space is left above the field.
const TEXT_ROW: u64 = 1;
const ABOVE: u32 = 3 * CHARACTER.1;

/// How many characters look like a square, and are the wall on each side.
const SQUARE: usize = 2;
/// The field with its walls, in characters.
const TEXT_WIDTH: usize = (WIDTH + 2) * SQUARE;
/// With the line above.
const TEXT_HEIGHT: usize = HEIGHT + 3;
/// The line with the score is longer than the field.
const LINE_WIDTH: usize = 70;

#[expect(clippy::large_enum_variant, reason = "there is only one")]
pub enum View {
    /// Where the field starts and how large a square is, in pixels.
    Window {
        window: Window,
        left: u32,
        cell: u32,
    },
    /// The column where the left wall starts.
    Terminal { terminal: Terminal, left: usize },
}

impl View {
    /// Call this only once.
    pub fn open() -> Result<Self, Error> {
        // SAFETY: this is the only one.
        if let Some(mut window) = unsafe { Window::from_shell("Snake", WINDOW_SIZE) }? {
            let (width, height) = window.console().size();
            let (columns, rows) = (WIDTH as u32, HEIGHT as u32);
            let cell = (width / (columns + 2)).min((height - ABOVE) / (rows + 1));
            window.console().show_cursor(false);
            return Ok(Self::Window {
                window,
                left: (width - columns * cell) / 2,
                cell,
            });
        }
        let console = Endpoint(capability(CONSOLE)?);
        let events = make(capability(MEMORY)?, kind::NOTIFICATION)?;
        let terminal = Terminal::new(console, Notification(events))?;
        let (columns, rows) = terminal.size()?;
        if columns < LINE_WIDTH || rows < TEXT_HEIGHT {
            terminal.print(
                line!("Snake needs {LINE_WIDTH} columns and {TEXT_HEIGHT} rows\n").as_str(),
            )?;
            return Err(Error::NoDevice);
        }
        // Another screen, so that the shell's text is still there afterwards. And
        // no cursor.
        terminal.print("\x1b[?1049h\x1b[?25l")?;
        let left = (columns - LINE_WIDTH) / 2;
        Ok(Self::Terminal { terminal, left })
    }

    pub fn close(&mut self) -> Result<(), Error> {
        match self {
            Self::Window { window, .. } => window.close(),
            Self::Terminal { terminal, .. } => terminal.print("\x1b[0m\x1b[?25h\x1b[?1049l"),
        }
    }

    /// Clears everything and draws the field with its walls.
    pub fn draw_empty_field(&mut self) -> Result<(), Error> {
        match self {
            Self::Window { window, left, cell } => {
                let field = Rectangle {
                    left: *left,
                    top: ABOVE,
                    width: WIDTH as u32 * *cell,
                    height: HEIGHT as u32 * *cell,
                };
                let wall = Rectangle {
                    left: field.left - WALL_WIDTH,
                    top: field.top - WALL_WIDTH,
                    width: field.width + 2 * WALL_WIDTH,
                    height: field.height + 2 * WALL_WIDTH,
                };
                let console = window.console();
                console.clear();
                console.fill(wall, WALL);
                console.fill(field, FIELD);
            }
            Self::Terminal { terminal, left } => {
                terminal.print("\x1b[0m\x1b[2J")?;
                for row in 0..HEIGHT + 2 {
                    let wall = row == 0 || row == HEIGHT + 1;
                    let inside = if wall { WALL } else { FIELD };
                    go_to(terminal, *left, row + 1)?;
                    paint(terminal, WALL, SQUARE)?;
                    paint(terminal, inside, TEXT_WIDTH - 2 * SQUARE)?;
                    paint(terminal, WALL, SQUARE)?;
                }
            }
        }
        Ok(())
    }

    /// Draws one square of the field.
    pub fn draw(&mut self, at: Point, color: Color) -> Result<(), Error> {
        match self {
            Self::Window { window, left, cell } => {
                let square = Rectangle {
                    left: *left + at.x as u32 * *cell + GAP,
                    top: ABOVE + at.y as u32 * *cell + GAP,
                    width: *cell - 2 * GAP,
                    height: *cell - 2 * GAP,
                };
                window.console().fill(square, color);
                Ok(())
            }
            Self::Terminal { terminal, left } => {
                go_to(terminal, *left + (at.x + 1) * SQUARE, at.y + 2)?;
                paint(terminal, color, SQUARE)
            }
        }
    }

    pub fn write_line(&mut self, text: &str) -> Result<(), Error> {
        match self {
            Self::Window { window, left, .. } => {
                let console = window.console();
                let column = left.div_ceil(CHARACTER.0).into();
                console
                    .move_cursor(column, TEXT_ROW)
                    .ok_or(Error::BadArgument)?;
                console.print(text.as_bytes());
                Ok(())
            }
            Self::Terminal { terminal, left } => {
                go_to(terminal, *left, 0)?;
                terminal.print("\x1b[0m")?;
                terminal.print(text)
            }
        }
    }

    pub fn read(&mut self) -> Result<Key, Error> {
        match self {
            Self::Window { window, .. } => loop {
                if let Some(key) = window.read(None)? {
                    return Ok(key);
                }
            },
            Self::Terminal { terminal, .. } => terminal.read(),
        }
    }

    pub fn read_until(&mut self, end: u64) -> Result<Option<Key>, Error> {
        match self {
            Self::Window { window, .. } => window.read(Some(end)),
            Self::Terminal { terminal, .. } => terminal.read_until(end),
        }
    }
}

fn go_to(terminal: &Terminal, column: usize, row: usize) -> Result<(), Error> {
    terminal.print(line!("\x1b[{};{}H", row + 1, column + 1).as_str())
}

/// Prints spaces with that color behind them.
fn paint(terminal: &Terminal, color: Color, count: usize) -> Result<(), Error> {
    let [_, red, green, blue] = color.to_be_bytes();
    terminal.print(line!("\x1b[48;2;{red};{green};{blue}m{:count$}", "").as_str())
}
