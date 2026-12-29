//! What the kernel and userspace agree on.
//!
//! A program makes a syscall with the `syscall` instruction. The number goes in
//! `rax` and arguments in the registers listed with each syscall. The result
//! comes back in `rax`: 0, or an [`Error`]. The instruction itself overwrites
//! `rcx` and `r11`. The kernel preserves every other register, unless the
//! syscall returns something in it.
//!
//! An IPC message is a label in `rsi` and four words in `rdx`, `r10`, `r8` and
//! `r9`. Their meaning is up to the programs. Received messages arrive in the
//! same registers, which keep their old values if the syscall fails.

#![no_std]
#![forbid(unsafe_code)]

/// Ends the calling program. `rdi` is its exit code.
pub const EXIT: u64 = 0;
/// Lets another thread run.
pub const YIELD: u64 = 1;
/// Writes to the kernel log. `rdi` is a handle to a log capability, `rsi` the
/// address of the text and `rdx` its length, up to [`MAX_LOG`].
pub const LOG: u64 = 2;

/// Sends a message to the endpoint in `rdi` and waits for the reply, which
/// replaces the message. Needs the send right.
pub const CALL: u64 = 3;
/// Waits for a call to the endpoint in `rdi`. Returns the message, and the
/// badge of the caller's capability in `rdi`. Needs the receive right.
pub const RECV: u64 = 4;
/// Sends a message back to the current caller, which works once per call.
pub const REPLY: u64 = 5;
/// Does [`REPLY`] if there is a current caller, and then [`RECV`] on the
/// endpoint in `rdi`. Doesn't reply if `rdi` is no good.
pub const REPLY_RECV: u64 = 6;
/// Sets the bits of the capability's badge in the notification in `rdi`. Needs
/// the send right.
pub const NOTIFY: u64 = 7;
/// Waits until any bit is set in the notification in `rdi`, clears them all and
/// returns them in `rdi`. Needs the receive right.
pub const WAIT: u64 = 8;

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
    /// The server ended before it replied, or nobody is left to answer.
    Disconnected = 6,
    /// There is no call to reply to. The caller may have ended.
    NoCaller = 7,
    /// The current caller must get its reply before the next call.
    ReplyPending = 8,
}

impl Error {
    pub const fn from_code(code: u64) -> Option<Self> {
        Some(match code {
            1 => Self::UnknownSyscall,
            2 => Self::BadHandle,
            3 => Self::MissingRight,
            4 => Self::BadAddress,
            5 => Self::TooLong,
            6 => Self::Disconnected,
            7 => Self::NoCaller,
            8 => Self::ReplyPending,
            _ => return None,
        })
    }
}
