//! A larger stack for a program that must have only one thread, as compositors do. The one
//! that a program starts with is small, because all of it takes memory at once.

use abi::FRAME_SIZE;
use core::{
    arch::asm,
    ffi::{c_int, c_void},
    ptr::null_mut,
};

unsafe extern "C" {
    fn mmap(
        start: *mut c_void,
        length: usize,
        protection: c_int,
        flags: c_int,
        file: c_int,
        offset: i64,
    ) -> *mut c_void;
    fn mprotect(start: *mut c_void, length: usize, protection: c_int) -> c_int;
}

/// Runs a function on a new stack of `size` bytes, and returns after it. Returns nothing if
/// there isn't enough memory. The stack is never given back.
pub fn run<T>(size: usize, function: impl FnOnce() -> T) -> Option<T> {
    struct Call<F, T> {
        function: Option<F>,
        result: Option<T>,
    }

    extern "C" fn start<F: FnOnce() -> T, T>(call: *mut Call<F, T>) {
        // SAFETY: it's there until `run` returns, and nothing else uses it now.
        let call = unsafe { &mut *call };
        call.result = call.function.take().map(|function| function());
    }

    /// What the caller's own functions choose.
    fn code<F: FnOnce() -> T, T>(_: &Call<F, T>) -> extern "C" fn(*mut Call<F, T>) {
        start::<F, T>
    }

    const READ_WRITE: c_int = 1 | 2;
    const PRIVATE_AND_EMPTY: c_int = 2 | 0x20;
    let guard = FRAME_SIZE as usize;
    let size = size.next_multiple_of(guard) + guard;
    // SAFETY: this only takes new memory.
    let stack = unsafe { mmap(null_mut(), size, READ_WRITE, PRIVATE_AND_EMPTY, -1, 0) };
    if stack.addr() as isize == -1 {
        return None;
    }
    // SAFETY: nothing uses it yet. Without this, an overflow would go unnoticed.
    unsafe { mprotect(stack, guard, 0) };
    let mut call = Call {
        function: Some(function),
        result: None,
    };
    let start = code(&call);
    // SAFETY: the new stack is as large as the function needs, as the caller says, and
    // aligned. All registers that a C function may change are listed, and the old stack is
    // kept in one that it may not change.
    unsafe {
        asm!(
            "mov r12, rsp",
            "mov rsp, {new}",
            "call {start}",
            "mov rsp, r12",
            new = in(reg) stack.addr() + size,
            start = in(reg) start,
            in("rdi") &raw mut call,
            out("r12") _,
            clobber_abi("C"),
        );
    }
    call.result
}
