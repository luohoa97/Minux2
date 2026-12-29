//! How to talk to the greeter, a service written in Blood.

/// Prints a greeting. The name is in the words, and its length in the label's
/// upper half, as in [`crate::serial::WRITE`]. Returns the visit's number.
pub const GREET: u64 = 1;
/// Returns the sum of 1 to the first word, up to [`MAX_SUM`].
pub const SUM: u64 = 2;
/// A bug, for init's tests: reads past the end of a list at the first word.
pub const CRASH: u64 = 666;

pub const MAX_SUM: u64 = 10_000;

pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
