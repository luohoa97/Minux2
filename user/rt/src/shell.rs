//! What the shell gives the programs it starts. They have no name server to ask
//! for more.
//!
//! With [`IN_WINDOW`] in the argument, a program gets a way to open windows.
//! Without, it gets the whole screen and the keyboard.

use crate::{Endpoint, display::Display, keyboard::Keyboard};

/// Set in the argument of programs that should open a window. The rest of the
/// argument is up to the program.
pub const IN_WINDOW: u64 = 1 << 63;

/// Instead of anything else in the argument: Snake opens its window, and then
/// never does anything again. Something to try `stop` on.
pub const HANG: u64 = IN_WINDOW - 1;

pub const DISPLAY: Display = Display(Endpoint(0));
pub const KEYBOARD: Keyboard = Keyboard(Endpoint(1));

/// With [`IN_WINDOW`], these instead.
pub const COMPOSITOR: Endpoint = Endpoint(0);
/// The program's own address space.
pub const SPACE: u64 = 1;
/// [`MEMORY_FRAMES`] of untyped memory.
pub const MEMORY: u64 = 2;
pub const MEMORY_FRAMES: u64 = 16;
