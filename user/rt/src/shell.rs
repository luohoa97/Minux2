//! What a program gets from the shell. It has no name server to ask for more.
//! The capabilities have these names on the [start page](crate::start), and only
//! those that the program's file of needs asks for are there.

/// A way to open windows.
pub const COMPOSITOR: &str = "compositor";
/// The shell's own terminal. See [`crate::terminal`].
pub const CONSOLE: &str = "console";
/// The program's own address space.
pub const SPACE: &str = "space";
/// Untyped memory.
pub const MEMORY: &str = "memory";
/// A grant of the [network](crate::network).
pub const NETWORK: &str = "network";
/// Lets the program play [sound](crate::sound).
pub const SOUND: &str = "sound";
/// Lets the program ask the user for a file. See [`crate::picker`]. Shells get the one
/// that introduces programs.
pub const PICKER: &str = "picker";
/// Comes after the name of a program, and makes that the file of its needs.
pub const NEEDS: &str = ".needs";

/// Only shells get these. The first is memory for the programs that they start.
/// The name server, if init started the program. Then it finds the console, the compositor
/// and so on there, and says when it's ready.
pub const NAMES: &str = "names";
pub const PROGRAM_MEMORY: &str = "program-memory";
/// See [`crate::services`].
pub const SERVICES: &str = "services";
