//! What the kernel and userspace agree on.
//!
//! A program makes a syscall with the `syscall` instruction. The number goes in
//! `rax` and arguments in `rdi`, `rsi` and `rdx`. The result comes back in
//! `rax`: 0, or an [`Error`]. The instruction itself overwrites `rcx` and
//! `r11`; the kernel preserves every other register.

#![no_std]
#![forbid(unsafe_code)]

/// Ends the calling program. `rdi` is its exit code.
pub const EXIT: u64 = 0;
/// Lets another thread run.
pub const YIELD: u64 = 1;
/// Writes to the kernel log. `rdi` is a handle to a log capability, `rsi` the
/// address of the text and `rdx` its length, up to [`MAX_LOG`].
pub const LOG: u64 = 2;

pub const MAX_LOG: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Error {
    UnknownSyscall = 1,
    /// The handle names no capability, or one of the wrong kind.
    BadHandle = 2,
    /// The capability doesn't allow this.
    MissingRight = 3,
    /// The program can't access that memory itself.
    BadAddress = 4,
    TooLong = 5,
}

impl Error {
    pub const fn from_code(code: u64) -> Option<Self> {
        Some(match code {
            1 => Self::UnknownSyscall,
            2 => Self::BadHandle,
            3 => Self::MissingRight,
            4 => Self::BadAddress,
            5 => Self::TooLong,
            _ => return None,
        })
    }
}
