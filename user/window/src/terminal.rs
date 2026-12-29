//! Text, rectangles and keys, in a window or with the drivers directly.

use crate::window::Window;
use abi::Error;
use rt::{
    Endpoint, Notification,
    display::{Display, Rectangle},
    keyboard::{Key, Keyboard},
    shell,
    start::capability,
    text,
};

/// What a window needs.
#[derive(Clone, Copy)]
pub struct Options {
    pub compositor: Endpoint,
    /// The program's own address space.
    pub space: u64,
    /// Untyped memory, about 16 frames.
    pub memory: u64,
    pub title: &'static str,
    /// In pixels, without the frame around it.
    pub size: (u32, u32),
}

/// Everything works like in [`rt::display`] and [`rt::keyboard`].
#[expect(clippy::large_enum_variant, reason = "there is only one")]
pub enum Terminal {
    Screen {
        display: Display,
        keyboard: Keyboard,
    },
    Window(Window),
}

impl Terminal {
    /// Opens a window.
    ///
    /// # Safety
    /// A program may only ever open one.
    pub unsafe fn open(options: Options) -> Result<Self, Error> {
        let Options {
            compositor,
            space,
            memory,
            title,
            size,
        } = options;
        // SAFETY: the caller promises that there is only one.
        unsafe { Window::open(compositor, space, memory, title, size) }.map(Self::Window)
    }

    /// Opens a window with what the shell gave this program. Without windows, this
    /// is the whole screen.
    ///
    /// # Safety
    /// A program may only ever open one.
    pub unsafe fn from_shell(title: &'static str, size: (u32, u32)) -> Result<Self, Error> {
        let Ok(compositor) = capability(shell::COMPOSITOR) else {
            return Ok(Self::Screen {
                display: Display(Endpoint(capability(shell::DISPLAY)?)),
                keyboard: Keyboard(Endpoint(capability(shell::KEYBOARD)?)),
            });
        };
        let options = Options {
            compositor: Endpoint(compositor),
            space: capability(shell::SPACE)?,
            memory: capability(shell::MEMORY)?,
            title,
            size,
        };
        // SAFETY: the caller promises that there is only one.
        unsafe { Self::open(options) }
    }

    /// Width and height in pixels.
    pub fn size(&mut self) -> Result<(u32, u32), Error> {
        match self {
            Self::Screen { display, .. } => display.size(),
            Self::Window(window) => Ok(window.console().size()),
        }
    }

    pub fn print(&mut self, text: &str) -> Result<(), Error> {
        self.write(text.as_bytes())
    }

    pub fn write(&mut self, text: &[u8]) -> Result<(), Error> {
        match self {
            Self::Screen { display, .. } => text::write_all(display.0, text),
            Self::Window(window) => {
                window.console().print(text);
                Ok(())
            }
        }
    }

    pub fn fill(&mut self, area: Rectangle, color: u32) -> Result<(), Error> {
        match self {
            Self::Screen { display, .. } => display.fill(area, color),
            Self::Window(window) => {
                window.console().fill(area, color);
                Ok(())
            }
        }
    }

    pub fn move_cursor(&mut self, column: u32, row: u32) -> Result<(), Error> {
        match self {
            Self::Screen { display, .. } => display.move_cursor(column, row),
            Self::Window(window) => window
                .console()
                .move_cursor(column.into(), row.into())
                .ok_or(Error::BadArgument),
        }
    }

    pub fn show_cursor(&mut self, show: bool) -> Result<(), Error> {
        match self {
            Self::Screen { display, .. } => display.show_cursor(show),
            Self::Window(window) => {
                window.console().show_cursor(show);
                Ok(())
            }
        }
    }

    pub fn clear(&mut self) -> Result<(), Error> {
        match self {
            Self::Screen { display, .. } => display.clear(),
            Self::Window(window) => {
                window.console().clear();
                Ok(())
            }
        }
    }

    /// Waits for the next key. Things that were drawn may only show up now.
    pub fn read(&mut self) -> Result<Key, Error> {
        loop {
            if let Some(key) = self.read_or_wake()? {
                return Ok(key);
            }
        }
    }

    /// Like [`Self::read`], but returns nothing if the window's notification
    /// got other bits. The caller must take them with [`Self::take_other`].
    pub fn read_or_wake(&mut self) -> Result<Option<Key>, Error> {
        match self {
            Self::Screen { keyboard, .. } => keyboard.read().map(Some),
            Self::Window(window) => window.read(None),
        }
    }

    /// The window's notification, which can wake up [`Self::read_or_wake`] with
    /// any bit but the first.
    pub fn notification(&self) -> Option<Notification> {
        match self {
            Self::Screen { .. } => None,
            Self::Window(window) => Some(window.notification()),
        }
    }

    /// Takes the bits that woke it up.
    pub fn take_other(&mut self) -> u64 {
        match self {
            Self::Screen { .. } => 0,
            Self::Window(window) => window.take_other(),
        }
    }

    /// Waits for the next key until the clock reaches a time.
    pub fn read_until(&mut self, end: u64) -> Result<Option<Key>, Error> {
        match self {
            Self::Screen { keyboard, .. } => keyboard.read_until(end),
            Self::Window(window) => window.read(Some(end)),
        }
    }

    /// Call this at the end. Closes the window, if there is one.
    pub fn close(&mut self) -> Result<(), Error> {
        match self {
            Self::Screen { .. } => Ok(()),
            Self::Window(window) => window.close(),
        }
    }
}
