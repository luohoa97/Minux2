//! Thread-local variables.

use crate::{
    heap,
    threads::{self, Thread},
};
use abi::Error;
use core::ptr;
use rt::syscall;

unsafe extern "C" {
    // From `user.ld`. Only the addresses of these mean something.
    static __tls_start: u8;
    static __tls_data_size: u8;
    static __tls_end: u8;
    static __tls_alignment: u8;
}

/// Room after the variables for what x86-64 code expects at `fs`: a pointer to
/// itself, and at 0x28 a number that detects stack overflows. What [`threads`] knows
/// about the thread is behind the first pointer.
const CONTROL_BLOCK: usize = 128;

fn alignment() -> usize {
    &raw const __tls_alignment as usize
}

/// How much the variables take, up to `fs`.
fn length() -> usize {
    let length = &raw const __tls_end as usize - &raw const __tls_start as usize;
    length.next_multiple_of(alignment())
}

/// How much room [`fill`] needs.
pub fn size() -> usize {
    length() + alignment() + CONTROL_BLOCK
}

/// Puts new variables below an address, where the linker expects them, right before
/// `fs`. Returns that.
///
/// # Safety
/// There must be [`size`] bytes below the address, which nothing else uses. What an
/// earlier thread left there doesn't matter.
pub unsafe fn fill(end: usize, thread: *const Thread) -> usize {
    let start = &raw const __tls_start;
    let data = &raw const __tls_data_size as usize;
    let pointer = (end - CONTROL_BLOCK) / alignment() * alignment();
    // SAFETY: the memory has room for the variables before `pointer` and for the control
    // block after it.
    unsafe {
        let first = (pointer - length()) as *mut u8;
        first.write_bytes(0, length() + CONTROL_BLOCK);
        ptr::copy_nonoverlapping(start, first, data);
        (pointer as *mut usize).write(pointer);
        ((pointer + 8) as *mut *const Thread).write(thread);
    }
    pointer
}

/// Where the variables start for such a pointer.
pub fn start(pointer: usize) -> usize {
    pointer - length()
}

/// Gives the program's first thread its variables.
///
/// # Safety
/// Call once, before anything uses a thread-local variable.
pub unsafe fn init() -> Result<(), Error> {
    let size = size();
    let block = heap::zeroed_pages(size).ok_or(Error::OutOfMemory)?;
    // SAFETY: that much is there, and new. The kernel only changes `fs`, which Rust code
    // doesn't use here.
    unsafe {
        let pointer = fill(block as usize + size, &raw const threads::FIRST);
        syscall(abi::SET_THREAD_POINTER, [pointer as u64, 0, 0, 0, 0, 0]).map(|_| ())
    }
}
