//! Where the terminal is: in a window, or on the whole screen.

use crate::{
    MEMORY, SCREEN, SPACE,
    draw::{MAX_COLUMNS, MAX_ROWS, Picture},
};
use abi::{Error, kind, rights};
use rt::{
    Notification,
    console::Canvas,
    display::{CHARACTER, Rectangle},
    keyboard::Keyboard,
    names::look_up,
    object::{copy, make},
    screen::Pixels,
};
use vt::{Key, Screen};
use window::Window;

/// Of the window: 80 columns and 30 rows.
const WINDOW_SIZE: (u32, u32) = (640, 480);

#[expect(clippy::large_enum_variant, reason = "there is only one")]
pub enum Place {
    Window(Window),
    Screen {
        pixels: Pixels,
        keyboard: Keyboard,
        events: Notification,
    },
}

impl Place {
    /// Call only one of these, and only once.
    pub fn window() -> Result<Self, Error> {
        let compositor = look_up("compositor").map_err(|_| Error::BadArgument)?;
        // SAFETY: this is the only one.
        let mut window =
            unsafe { Window::open(compositor, SPACE, MEMORY, "Terminal", WINDOW_SIZE) }?;
        // This draws its own.
        window.console().show_cursor(false);
        Ok(Self::Window(window))
    }

    pub fn whole_screen() -> Result<Self, Error> {
        let keyboard = Keyboard(look_up("keyboard").map_err(|_| Error::BadArgument)?);
        let mut pixels = Pixels::map(SCREEN, SPACE, MEMORY)?;
        let (width, height) = pixels.size();
        let everything = Rectangle {
            left: 0,
            top: 0,
            width,
            height,
        };
        pixels.fill(everything, vt::BACKGROUND);
        let events = make(MEMORY, kind::NOTIFICATION)?;
        keyboard.listen(copy(events, rights::SEND | rights::GRANT, 1)?)?;
        Ok(Self::Screen {
            pixels,
            keyboard,
            events: Notification(events),
        })
    }

    /// Columns and rows.
    pub fn size(&mut self) -> (usize, usize) {
        let (width, height) = match self {
            Self::Window(window) => window.console().size(),
            Self::Screen { pixels, .. } => pixels.size(),
        };
        let columns = (width / CHARACTER.0) as usize;
        let rows = (height / CHARACTER.1) as usize;
        (columns.min(MAX_COLUMNS), rows.min(MAX_ROWS))
    }

    /// Notified when [`Self::next_key`] may have something.
    pub fn events(&self) -> Notification {
        match self {
            Self::Window(window) => window.notification(),
            Self::Screen { events, .. } => *events,
        }
    }

    /// The next key, without waiting.
    pub fn next_key(&mut self) -> Result<Option<Key>, Error> {
        match self {
            Self::Window(window) => window.read(Some(0)),
            Self::Screen { keyboard, .. } => keyboard.read_once(0),
        }
    }

    /// When a key that is held down counts as pressed again.
    pub fn next_repeat(&self) -> Option<u64> {
        match self {
            Self::Window(window) => window.next_repeat(),
            // The keyboard does that.
            Self::Screen { .. } => None,
        }
    }

    pub fn draw(
        &mut self,
        screen: &mut Screen<MAX_COLUMNS, MAX_ROWS>,
        picture: &mut Picture,
    ) -> Result<(), Error> {
        match self {
            Self::Window(window) => {
                picture.draw(screen, window.console().canvas());
                window.present()
            }
            Self::Screen { pixels, .. } => {
                picture.draw(screen, pixels);
                Ok(())
            }
        }
    }

    pub fn close(&mut self) -> Result<(), Error> {
        match self {
            Self::Window(window) => window.close(),
            Self::Screen { .. } => Ok(()),
        }
    }
}
