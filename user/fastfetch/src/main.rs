//! `fastfetch` 2.73.1: a logo, and what there is to know about the computer. What is in
//! `source/` is unchanged, `glue/` has the answers that are different on every system, and
//! `import.sh` brings a newer version.

#![no_std]
#![no_main]

use abi::FRAME_SIZE;
use minux_c as _;
use rt::{pool::Account, shell::POOL, start::capability};

/// How much memory there is for programs, and how much of that is free, in bytes. The kernel's
/// own isn't in there. Whoever may ask for memory may know that.
///
/// # Safety
/// Both must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn minux_memory(total: *mut u64, free: *mut u64) -> bool {
    let usage = capability(POOL).and_then(|pool| Account(pool).usage());
    let Ok(usage) = usage else {
        return false;
    };
    // SAFETY: the caller guarantees it.
    unsafe {
        total.write(usage.total * FRAME_SIZE);
        free.write(usage.free * FRAME_SIZE);
    }
    true
}
