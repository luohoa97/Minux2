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
/// Comes after the name of a program, and makes that the file of its needs.
pub const NEEDS: &str = ".needs";

/// Restarts services. See [`crate::services::restart`].
pub const RESTART: &str = "restart";
/// Turns the computer off. See [`crate::services::power`].
pub const POWER: &str = "power";

/// The name server, if init started the program. Then it finds the console, the compositor
/// and so on there, and says when it's ready.
pub const NAMES: &str = "names";
/// Memory for the programs that a shell starts. Only shells get this.
pub const PROGRAM_MEMORY: &str = "program-memory";
/// The list of [`crate::services`]. Programs can get it from a shell, too.
pub const SERVICES: &str = "services";
/// The names of the programs that a shell started. See [`crate::services::Programs`].
pub const PROGRAMS: &str = "programs";
