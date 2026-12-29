//! `vfork`, for programs that start others. Nothing is copied: the "child" is this same
//! program, which goes on until it calls `execve` or `exit`. Those jump back to where
//! `vfork` was called, and it returns a second time, for the parent. What the child did
//! until then, like closing files, stays done.
//!
//! What a program can start is up to its hook, see [`use_starter`], or else what
//! `posix_spawn` can. There is one child at a time, and the program must not have threads.

use crate::{
    Local,
    descriptors::fail,
    files::Failure,
    jump::{_longjmp, _setjmp},
    lock,
    posix::set_errno,
    processes::posix_spawn,
};
use core::{
    arch::naked_asm,
    cell::UnsafeCell,
    ffi::{CStr, c_char},
    ptr::null,
};

/// Starts the program with this path. Returns whether there is one.
pub type Starter = fn(path: &str) -> bool;

struct State {
    starter: Option<Starter>,
    /// The child runs.
    is_child: bool,
}

static STATE: Local<State> = Local::new(State {
    starter: None,
    is_child: false,
});

/// What `_setjmp` saves.
#[repr(transparent)]
struct Place(UnsafeCell<[u64; 8]>);

// SAFETY: only programs without threads use it.
unsafe impl Sync for Place {}

static PLACE: Place = Place(UnsafeCell::new([0; 8]));

/// The number that the parent gets if there is no real one. No program has it.
pub(crate) const SOMEONE: i32 = i32::MAX;

/// Makes this start what a child wants to become. The arguments and the environment are
/// up to it.
pub fn use_starter(starter: Starter) {
    STATE.with(|state| state.starter = Some(starter));
}

/// Returns twice, like `setjmp`: 0 now, and later what [`end_child`] says.
///
/// # Safety
/// As in C: the function that calls this must not return as the child.
#[unsafe(no_mangle)]
#[unsafe(naked)]
unsafe extern "C" fn vfork() -> i32 {
    naked_asm!(
        "sub rsp, 8",
        "call {begin}",
        "add rsp, 8",
        "test eax, eax",
        "js 2f",
        "lea rdi, [rip + {place}]",
        "jmp {setjmp}", // as if it was called instead of this
        "2: ret",
        begin = sym begin_child,
        place = sym PLACE,
        setjmp = sym _setjmp,
    )
}

/// Returns -1 if there can't be a child.
extern "C" fn begin_child() -> i32 {
    STATE.with(|state| {
        if state.is_child || lock::is_on() {
            return fail(Failure::NotPermitted);
        }
        state.is_child = true;
        0
    })
}

/// Goes back to the parent if this is the child, with the number of what it started.
/// Otherwise does nothing. The caller must not hold the lock or own anything, since this
/// doesn't return.
pub(crate) fn end_child(number: i32) {
    let was_child = STATE.with(|state| core::mem::replace(&mut state.is_child, false));
    if was_child {
        // SAFETY: `vfork` was called, and the function that did hasn't returned.
        unsafe { _longjmp(PLACE.0.get().cast(), number) }
    }
}

/// `execve`, if this is the child. Only returns if it isn't, or with an error.
///
/// # Safety
/// As in C.
pub(crate) unsafe fn become_program(
    path: *const c_char,
    arguments: *const *const c_char,
    environment: *const *const c_char,
) -> Option<i32> {
    let starter = STATE.with(|state| state.is_child.then_some(state.starter))?;
    let mut number = SOMEONE;
    // SAFETY: the caller guarantees all of it.
    let error = unsafe {
        match starter {
            Some(starter) if CStr::from_ptr(path).to_str().is_ok_and(starter) => 0,
            Some(_) => Failure::NotFound as i32,
            None => posix_spawn(
                &raw mut number,
                path,
                null(),
                null(),
                arguments,
                environment,
            ),
        }
    };
    if error == 0 {
        end_child(number);
    }
    Some(set_errno(error))
}
