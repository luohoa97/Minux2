//! What each program may do at a compositor beyond its own windows. Init's service list
//! decides that, and says it with the compositor's argument.
//!
//! The lowest 16 bits are the badge of the input driver. Nobody else can say that a key was
//! pressed. The next 16 are the one of the program that asks the user about permissions. Each
//! byte of the upper half can name a program that may do more than others: its badge is in the
//! lower five bits, and its rights are in the three above. The compositor says what they mean.

use crate::connections;
use abi::Error;
use core::{
    ffi::c_int,
    sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
};

static RIGHTS: AtomicU32 = AtomicU32::new(0);
/// The badge of the program that may ask the user, or 0.
static PROMPT: AtomicU64 = AtomicU64::new(0);

/// Lets programs connect, with the rights from the argument. `endpoint` is this program's own.
pub fn allow(endpoint: u64, argument: u64) -> Result<(), Error> {
    connections::allow(endpoint, argument & 0xffff, [0; 2])?;
    let_ask(argument >> 16 & 0xffff);
    RIGHTS.store((argument >> 32) as u32, Relaxed);
    Ok(())
}

/// Says which program asks the user about permissions, by its badge. For compositors whose
/// argument says something else about the other programs, as Weston's does.
pub fn let_ask(badge: u64) {
    PROMPT.store(badge, Relaxed);
}

/// The rights of the program at the other end of a socket.
#[unsafe(no_mangle)]
extern "C" fn minux_rights(socket: c_int) -> u32 {
    let Some(badge) = connections::caller(socket).filter(|badge| *badge != 0) else {
        return 0;
    };
    let programs = RIGHTS.load(Relaxed).to_le_bytes();
    programs
        .iter()
        .filter(|program| u64::from(**program & 0x1f) == badge)
        .fold(0, |rights, program| rights | u32::from(program >> 5))
}

/// Whether the program at the other end asks the user about permissions.
#[unsafe(no_mangle)]
extern "C" fn minux_may_prompt(socket: c_int) -> bool {
    let prompt = PROMPT.load(Relaxed);
    prompt != 0 && connections::caller(socket) == Some(prompt)
}
