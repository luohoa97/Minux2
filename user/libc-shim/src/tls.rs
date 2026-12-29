//! Thread-local variables of the program's only thread.

use crate::heap;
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
/// itself, and at 0x28 a number that detects stack overflows.
const CONTROL_BLOCK: usize = 128;

/// Puts the variables where the linker expects them, right before `fs`.
///
/// # Safety
/// Call once, before anything uses a thread-local variable.
pub unsafe fn init() -> Result<(), Error> {
    let start = &raw const __tls_start;
    let data = &raw const __tls_data_size as usize;
    let alignment = &raw const __tls_alignment as usize;
    let size = &raw const __tls_end as usize - start as usize;
    let size = size.next_multiple_of(alignment);

    let block = heap::zeroed_pages(size + alignment + CONTROL_BLOCK).ok_or(Error::OutOfMemory)?;
    let pointer = (block as usize + size).next_multiple_of(alignment);
    // SAFETY: the new memory has room for the variables before `pointer` and
    // for the control block after it. The kernel only changes `fs`, which Rust
    // code doesn't use here.
    unsafe {
        ptr::copy_nonoverlapping(start, (pointer - size) as *mut u8, data);
        (pointer as *mut usize).write(pointer);
        syscall(abi::SET_THREAD_POINTER, [pointer as u64, 0, 0, 0, 0, 0]).map(|_| ())
    }
}
