//! `signal.h`. The kernel knows no signals. They come from control and C, from programs
//! that this one started, and from the program itself.
//!
//! What happens outside goes to the first thread, which runs no code of the program
//! otherwise, see [`crate::threads`]. It calls the handlers. So they run beside the
//! program instead of interrupting it, and nothing fails with `EINTR`. Only a program with
//! one thread that waits for the terminal's input does, because editors count on it.
//!
//! Nobody could have a program that stopped go on, so none ever stops.

use crate::{
    Local,
    descriptors::{What, add_new},
    lock::{hold, pause},
    posix::{EINVAL, set_errno},
    proc, processes, threads,
};
use core::{ffi::c_void, mem::transmute, ptr::null};

pub const SIGINT: i32 = 2;
pub const SIGKILL: i32 = 9;
pub const SIGPIPE: i32 = 13;
pub const SIGCHLD: i32 = 17;
const SIGCONT: i32 = 18;
const SIGSTOP: i32 = 19;
const SIGTTOU: i32 = 22;
const SIGURG: i32 = 23;
pub const SIGWINCH: i32 = 28;
const COUNT: usize = 65;

const DEFAULT: usize = 0;
const IGNORE: usize = 1;

const SA_SIGINFO: i32 = 4;
const SA_RESTART: i32 = 0x1000_0000;
const SA_RESETHAND: i32 = 0x8000_0000_u32 as i32;

/// `struct sigaction`.
#[derive(Clone, Copy)]
#[repr(C)]
struct Action {
    /// [`DEFAULT`], [`IGNORE`] or a function.
    handler: usize,
    mask: [u64; 16],
    flags: i32,
    restorer: usize,
}

const _: () = assert!(size_of::<Action>() == 152);

static ACTIONS: Local<[Action; COUNT]> = Local::new(
    [Action {
        handler: DEFAULT,
        mask: [0; 16],
        flags: 0,
        restorer: 0,
    }; COUNT],
);

/// How many handlers ran that interrupt what the program waits for.
static INTERRUPTING: Local<u64> = Local::new(0);

/// Signals that came while the program held them back.
static PENDING: Local<u64> = Local::new(0);

const fn bit(signal: i32) -> u64 {
    1 << (signal - 1)
}

/// How often a signal interrupted this program so far.
pub fn interrupting() -> u64 {
    INTERRUPTING.with(|count| *count)
}

fn is_signal(signal: i32) -> bool {
    (1..COUNT as i32).contains(&signal)
}

/// Whether nobody would notice this signal.
pub fn is_ignored(signal: i32) -> bool {
    match ACTIONS.with(|all| all[signal as usize].handler) {
        DEFAULT => !is_deadly(signal),
        handler => handler == IGNORE,
    }
}

fn is_ignored_by_choice(signal: i32) -> bool {
    ACTIONS.with(|all| all[signal as usize].handler) == IGNORE
}

/// Does what the program wants for a signal, or ends it. Handlers run without the lock.
pub fn deliver(signal: i32) {
    if is_ignored(signal) {
        // It stops and goes on at once.
        if matches!(signal, SIGSTOP..=SIGTTOU) && !is_ignored_by_choice(signal) {
            deliver(SIGCONT);
        }
        return;
    }
    if threads::main_mask() & bit(signal) != 0 {
        PENDING.with(|pending| *pending |= bit(signal));
        return;
    }
    let action = ACTIONS.with(|all| {
        let action = all[signal as usize];
        if action.flags & SA_RESETHAND != 0 {
            all[signal as usize].handler = DEFAULT;
        }
        action
    });
    if action.handler == DEFAULT {
        threads::end_program(128 + signal as u64);
    }
    if action.flags & SA_RESTART == 0 {
        INTERRUPTING.with(|count| *count += 1);
    }
    // `siginfo_t` has 128 bytes, and starts with the number.
    let mut info = [0_i32; 32];
    info[0] = signal;
    let error = crate::posix::errno();
    let _paused = pause();
    // SAFETY: C code said that this is such a function.
    unsafe {
        if action.flags & SA_SIGINFO != 0 {
            let handler: extern "C" fn(i32, *const i32, *const c_void) = transmute(action.handler);
            handler(signal, info.as_ptr(), null());
        } else {
            let handler: extern "C" fn(i32) = transmute(action.handler);
            handler(signal);
        }
    }
    set_errno(error);
}

/// # Safety
/// `new` must be null or valid, and `old` null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigaction(signal: i32, new: *const Action, old: *mut Action) -> i32 {
    if !is_signal(signal) || (!new.is_null() && matches!(signal, SIGKILL | SIGSTOP)) {
        return set_errno(EINVAL);
    }
    // SAFETY: the caller guarantees it.
    let new = unsafe { new.as_ref() }.copied();
    let before = ACTIONS.with(|all| {
        let before = all[signal as usize];
        if let Some(new) = new {
            all[signal as usize] = new;
        }
        before
    });
    if !old.is_null() {
        // SAFETY: as above.
        unsafe { old.write(before) };
    }
    0
}

#[unsafe(no_mangle)]
extern "C" fn signal(signal: i32, handler: usize) -> usize {
    if !is_signal(signal) || matches!(signal, SIGKILL | SIGSTOP) {
        return set_errno(EINVAL) as isize as usize;
    }
    ACTIONS.with(|all| {
        let action = &mut all[signal as usize];
        action.flags = 0;
        core::mem::replace(&mut action.handler, handler)
    })
}

/// # Safety
/// `new` must be null or valid, and `old` null or valid for a write.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pthread_sigmask(how: i32, new: *const u64, old: *mut [u64; 16]) -> i32 {
    const BLOCK: i32 = 0;
    const UNBLOCK: i32 = 1;
    const SET: i32 = 2;
    let _lock = hold();
    let mask = &threads::current().mask;
    let before = mask.get();
    // SAFETY: the caller guarantees it.
    if let Some(new) = unsafe { new.as_ref() } {
        let after = match how {
            BLOCK => before | new,
            UNBLOCK => before & !new,
            SET => *new,
            _ => return EINVAL,
        };
        mask.set(after & !bit(SIGKILL) & !bit(SIGSTOP));
    }
    if !old.is_null() {
        let mut all = [0; 16];
        all[0] = before;
        // SAFETY: as above.
        unsafe { old.write(all) };
    }
    loop {
        let ready = PENDING.with(|pending| *pending) & !threads::main_mask();
        if ready == 0 {
            return 0;
        }
        let signal = ready.trailing_zeros() as i32 + 1;
        PENDING.with(|pending| *pending &= !bit(signal));
        deliver(signal);
    }
}

/// # Safety
/// As for [`pthread_sigmask`].
#[unsafe(no_mangle)]
unsafe extern "C" fn sigprocmask(how: i32, new: *const u64, old: *mut [u64; 16]) -> i32 {
    // SAFETY: passed on to the caller.
    match unsafe { pthread_sigmask(how, new, old) } {
        0 => 0,
        error => set_errno(error),
    }
}

/// # Safety
/// `set` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigpending(set: *mut [u64; 16]) -> i32 {
    let mut all = [0; 16];
    all[0] = PENDING.with(|pending| *pending);
    // SAFETY: the caller guarantees it.
    unsafe { set.write(all) };
    0
}

/// # Safety
/// `set` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigemptyset(set: *mut [u64; 16]) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { set.write([0; 16]) };
    0
}

/// # Safety
/// `set` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigfillset(set: *mut [u64; 16]) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { set.write([u64::MAX; 16]) };
    0
}

/// # Safety
/// `set` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigaddset(set: *mut u64, signal: i32) -> i32 {
    if !is_signal(signal) {
        return set_errno(EINVAL);
    }
    // SAFETY: the caller guarantees it.
    unsafe { *set |= bit(signal) };
    0
}

/// # Safety
/// `set` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigdelset(set: *mut u64, signal: i32) -> i32 {
    if !is_signal(signal) {
        return set_errno(EINVAL);
    }
    // SAFETY: the caller guarantees it.
    unsafe { *set &= !bit(signal) };
    0
}

/// # Safety
/// `set` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigismember(set: *const u64, signal: i32) -> i32 {
    if !is_signal(signal) {
        return set_errno(EINVAL);
    }
    // SAFETY: the caller guarantees it.
    (unsafe { *set } & bit(signal) != 0).into()
}

/// Handlers use the stack of the first thread, so another one makes no difference.
///
/// # Safety
/// `old` must be null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn sigaltstack(_new: *const c_void, old: *mut [usize; 3]) -> i32 {
    const SS_DISABLE: usize = 2;
    if !old.is_null() {
        // SAFETY: the caller guarantees it.
        unsafe { old.write([0, SS_DISABLE, 0]) };
    }
    0
}

/// It never has anything to read, so signals still go to the handlers.
#[unsafe(no_mangle)]
extern "C" fn signalfd(_number: i32, _mask: *const u64, flags: i32) -> i32 {
    add_new(What::Signals, flags)
}

/// The handler runs in this thread, as on Linux.
#[unsafe(no_mangle)]
pub extern "C" fn raise(signal: i32) -> i32 {
    if !is_signal(signal) {
        return set_errno(EINVAL);
    }
    let _lock = hold();
    deliver(signal);
    0
}

/// This program can only reach itself, those that it started, and those that it was lent
/// for this. They can't get
/// signals, so what would end them does that at once, and nothing else has an effect.
#[unsafe(no_mangle)]
extern "C" fn kill(process: i32, signal: i32) -> i32 {
    if signal != 0 && !is_signal(signal) {
        return set_errno(EINVAL);
    }
    let _lock = hold();
    let own = proc::own_numbers().map_or(1, |(process, _)| process);
    match (process, signal) {
        (_, 0) if process == 0 || process == own => 0,
        (_, signal) if process == 0 || process == own => raise(signal),
        (1.., _) => processes::signal(process, signal).map_or_else(set_errno, |()| 0),
        (_, _) => killpg(process.wrapping_neg(), signal),
    }
}

#[unsafe(no_mangle)]
extern "C" fn killpg(group: i32, signal: i32) -> i32 {
    let own = proc::own_numbers().map_or(processes::OWN_GROUP, |(_, group)| group);
    match group {
        _ if group == 0 || group == own => kill(0, signal),
        _ => processes::signal_group(group, signal).map_or_else(set_errno, |()| 0),
    }
}

/// Whether this ends a program that does nothing about it.
pub fn is_deadly(signal: i32) -> bool {
    !matches!(
        signal,
        0 | SIGCHLD | SIGCONT | SIGSTOP..=SIGTTOU | SIGURG | SIGWINCH
    )
}
