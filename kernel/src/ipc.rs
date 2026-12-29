//! Carries out what [`kcore::ipc`] decides: copies messages between threads, and
//! blocks and wakes them.
//!
//! A message stays in the sender's saved registers until it's delivered
//! straight into the receiver's.

use crate::{
    process::{HANDLES, Process},
    syscall::lookup_error,
    thread::{self, MAX_THREADS, Wake},
    trap::TrapFrame,
};
use abi::Error;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use kcore::{
    capability::{LookupError, Table},
    ipc::{
        CallOutcome, EndpointId, NotificationId, ReceiveError, ReceiveOutcome, Receiver, Router,
        WaitOutcome,
    },
};

/// How many endpoints there can be, and how many notifications.
const MAX_OBJECTS: usize = 16;

static mut ROUTER: Router<MAX_THREADS, MAX_OBJECTS> = Router::new();

/// Whether a thread that hands over a message and blocks switches straight to
/// the receiver. Otherwise the receiver waits for its turn in the scheduler.
/// Off only in tests, which check that both ways give the same results.
static FAST_PATH: AtomicBool = AtomicBool::new(true);

/// How often the fast path was taken, so the tests know that they covered it.
static FAST_SWITCHES: AtomicU64 = AtomicU64::new(0);

pub fn fast_switches() -> u64 {
    FAST_SWITCHES.load(Ordering::Relaxed)
}

pub fn use_fast_path(on: bool) {
    FAST_PATH.store(on, Ordering::Relaxed);
}

/// Runs `f` on the router. `f` must not switch threads.
fn with_router<T>(f: impl FnOnce(&mut Router<MAX_THREADS, MAX_OBJECTS>) -> T) -> T {
    thread::assert_interrupts_off();
    let router = &raw mut ROUTER;
    // SAFETY: with interrupts off on one CPU, nothing else is using this.
    f(unsafe { &mut *router })
}

pub fn create_endpoint() -> Option<EndpointId> {
    with_router(Router::create_endpoint)
}

pub fn create_notification() -> Option<NotificationId> {
    with_router(Router::create_notification)
}

/// Sends the current thread's message and waits for the reply.
pub fn call(handle: u64) -> Result<(), Error> {
    let caller = thread::current();
    let to = find(|table| table.sender(handle))?;
    match with_router(|router| router.call(caller, to)) {
        Ok(CallOutcome::Deliver { server }) => {
            copy_message(caller, server);
            set_value(server, to.badge());
            hand_over(server)
        }
        Ok(CallOutcome::Block) => thread::block(),
        Err(kcore::ipc::Disconnected) => Err(Error::Disconnected),
    }
}

pub fn receive(handle: u64) -> Result<(), Error> {
    let from = find(|table| table.receiver(handle))?;
    take_call(from).unwrap_or_else(|Blocked| thread::block())
}

pub fn reply() -> Result<(), Error> {
    let server = thread::current();
    let caller = with_router(|router| router.reply(server)).ok_or(Error::NoCaller)?;
    copy_message(server, caller);
    thread::wake(caller, Ok(()));
    Ok(())
}

pub fn reply_receive(handle: u64) -> Result<(), Error> {
    let server = thread::current();
    // Before replying, so that a bad handle changes nothing.
    let from = find(|table| table.receiver(handle))?;
    let caller = with_router(|router| router.reply(server));
    if let Some(caller) = caller {
        copy_message(server, caller);
    }
    match (take_call(from), caller) {
        (Err(Blocked), Some(caller)) => hand_over(caller),
        (Err(Blocked), None) => thread::block(),
        (Ok(result), caller) => {
            if let Some(caller) = caller {
                thread::wake(caller, Ok(()));
            }
            result
        }
    }
}

pub fn notify(handle: u64) -> Result<(), Error> {
    let to = find(|table| table.notifier(handle))?;
    if let Some((thread, bits)) = with_router(|router| router.notify(to)) {
        set_value(thread, bits);
        thread::wake(thread, Ok(()));
    }
    Ok(())
}

pub fn wait(handle: u64) -> Result<(), Error> {
    let thread = thread::current();
    let on = find(|table| table.waiter(handle))?;
    match with_router(|router| router.wait(thread, on)) {
        WaitOutcome::Ready { bits } => {
            set_value(thread, bits);
            Ok(())
        }
        WaitOutcome::Block => thread::block(),
    }
}

/// Wakes everyone who would otherwise wait forever for a program that ended.
pub fn program_ended(thread: usize, process: &Process) {
    if let Some(caller) = with_router(|router| router.remove(thread)) {
        thread::wake(caller, Err(Error::Disconnected));
    }
    for endpoint in process.capabilities.receivable() {
        let still_served = thread::any_other_program(thread, |other| {
            other.capabilities.receivable().any(|e| e == endpoint)
        });
        if !still_served {
            let released = with_router(|router| router.close(endpoint));
            for (thread, _) in released.iter().enumerate().filter(|(_, r)| **r) {
                thread::wake(thread, Err(Error::Disconnected));
            }
        }
    }
}

struct Blocked;

/// Gives the current thread the next call, or marks it as waiting for one. In
/// that case the caller of this function must block it.
fn take_call(from: Receiver) -> Result<Wake, Blocked> {
    let server = thread::current();
    match with_router(|router| router.receive(server, from)) {
        Ok(ReceiveOutcome::Deliver { caller, badge }) => {
            copy_message(caller, server);
            set_value(server, badge);
            Ok(Ok(()))
        }
        Ok(ReceiveOutcome::Block) => Err(Blocked),
        Err(ReceiveError::ReplyPending) => Ok(Err(Error::ReplyPending)),
        Err(ReceiveError::Disconnected) => Ok(Err(Error::Disconnected)),
    }
}

/// Blocks the current thread and lets `next` carry on.
fn hand_over(next: usize) -> Wake {
    thread::wake(next, Ok(()));
    if FAST_PATH.load(Ordering::Relaxed) {
        FAST_SWITCHES.fetch_add(1, Ordering::Relaxed);
        thread::block_and_run(next)
    } else {
        thread::block()
    }
}

/// Looks something up in the current program's capabilities.
fn find<T>(f: impl FnOnce(&Table<HANDLES>) -> Result<T, LookupError>) -> Result<T, Error> {
    thread::with_process(|process| f(&process.capabilities)).map_err(lookup_error)
}

/// Copies the message registers of one thread in a syscall to another.
fn copy_message(from: usize, to: usize) {
    let (from, to): (*const TrapFrame, _) = (thread::user_frame(from), thread::user_frame(to));
    // SAFETY: both threads are in an IPC syscall, so their frames are in place,
    // and nothing holds a reference to them.
    unsafe {
        (*to).rsi = (*from).rsi;
        (*to).rdx = (*from).rdx;
        (*to).r10 = (*from).r10;
        (*to).r8 = (*from).r8;
        (*to).r9 = (*from).r9;
    }
}

/// Sets the register that returns a badge or notification bits.
fn set_value(thread: usize, value: u64) {
    // SAFETY: as in `copy_message`.
    unsafe { (*thread::user_frame(thread)).rdi = value };
}
