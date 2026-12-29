//! What the shell gives the programs it starts: only the screen and the
//! keyboard. They have no name server to ask for more.

use crate::{Endpoint, display::Display, keyboard::Keyboard};

pub const DISPLAY: Display = Display(Endpoint(0));
pub const KEYBOARD: Keyboard = Keyboard(Endpoint(1));
