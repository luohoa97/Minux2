//! What a program gets from the shell. It has no name server to ask for more.
//! The capabilities have these names on the [start page](crate::start), and only
//! those that the program's file of needs asks for are there.

/// A way to open windows.
pub const COMPOSITOR: &str = "compositor";
/// The whole screen, where there are no windows.
pub const DISPLAY: &str = "display";
pub const KEYBOARD: &str = "keyboard";
/// The program's own address space.
pub const SPACE: &str = "space";
/// Untyped memory.
pub const MEMORY: &str = "memory";
/// Comes after the name of a program, and makes that the file of its needs.
pub const NEEDS: &str = ".needs";

/// Only shells get these. The first is memory for the programs that they start.
pub const PROGRAM_MEMORY: &str = "program-memory";
/// See [`crate::services`].
pub const SERVICES: &str = "services";
