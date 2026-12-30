//! How the command `hatpak` asks for programs for everyone. The service `hatpaks` has those, and
//! is the same program. It gets everything from the repositories that came with the system by
//! itself, so nobody can hand it a file. It asks the service for accounts whether the user may
//! do that, and said yes.
//!
//! Everyone can read what is there, so nothing here is about that.

/// Whether the user may change these programs at all.
pub const MAY: u64 = 1;
/// Installs the program whose name is in the words. The upper half of the label is the place of
/// its repository in [`defaults`](crate::defaults).
pub const INSTALL: u64 = 2;
/// Removes the one with this name.
pub const REMOVE: u64 = 3;
/// Gets newer versions of all of them. Anyone may ask for that.
pub const UPDATE: u64 = 4;
/// Returns [`PART`] bytes of what the user should read. The words are the number from the
/// answer, and where to start.
pub const TEXT: u64 = 5;
pub const PART: usize = 32;

/// It worked. After this and [`FAILED`], the words are the number of a text and its length.
pub const DONE: u64 = 0;
pub const FAILED: u64 = 1;
/// The user doesn't manage this computer.
pub const NOT_ALLOWED: u64 = 2;
/// The user has to say yes in the prompt first.
pub const NOT_CONFIRMED: u64 = 3;
/// The call makes no sense, or the text is gone, because someone else asked for something.
pub const UNKNOWN: u64 = 4;
