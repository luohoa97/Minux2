//! Carries out what [`kcore::ipc`] decides: copies messages between threads, and
//! blocks and wakes them.
//!
//! A message stays in the sender's saved registers until it's delivered
//! straight into the receiver's.

use crate::{
    kernel, smp,
    thread::{self, MAX_THREADS, Wake},
    timer,
    trap::TrapFrame,
};
use abi::Error;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use kcore::{
    capability::Rights,
    ipc::{
        CallOutcome, EitherOutcome, Notifier, ReceiveOutcome, Receiver, ReplyPending, Router,
        WaitOutcome, Woken,
    },
    object::{ObjectId, Objects},
    schedule::Callers,
};

static mut ROUTER: Router<MAX_THREADS> = Router::new();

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
fn with_router<T>(f: impl FnOnce(&mut Router<MAX_THREADS>) -> T) -> T {
    smp::assert_locked();
    let router = &raw mut ROUTER;
    // SAFETY: with the lock, nothing else is using this.
    f(unsafe { &mut *router })
}

/// The same with the objects, which have the queues.
fn route<T>(f: impl FnOnce(&mut Router<MAX_THREADS>, &mut Objects) -> T) -> T {
    kernel::with(|kernel| with_router(|router| f(router, &mut kernel.objects)))
}

/// Whom each server works for.
pub fn callers() -> &'static impl Callers {
    smp::assert_locked();
    let router = &raw const ROUTER;
    // SAFETY: as in `with_router`. The scheduler never holds on to this while it calls
    // anything here.
    unsafe { &*router }
}

/// Sends the current thread's message and waits for the reply.
pub fn call(handle: u64) -> Result<(), Error> {
    let caller = thread::current();
    let to = kernel::with(|k| k.look_up(|objects, table| objects.sender(table, handle)))?;
    check_capability(caller)?;
    match route(|router, objects| router.call(caller, to, objects)) {
        CallOutcome::Deliver { server } => {
            copy_message(caller, server);
            set_value(server, to.badge());
            hand_over(server)
        }
        CallOutcome::Block => thread::block(deadline()),
    }
}

pub fn receive(handle: u64) -> Result<(), Error> {
    let from = find_receiver(handle)?;
    thread::settle();
    take_call(from).unwrap_or_else(|Blocked| thread::block(deadline()))
}

/// Takes a call or the bits of a notification, whichever comes first.
pub fn receive_or_wait(endpoint: u64, notification: u64) -> Result<(), Error> {
    let server = thread::current();
    let from = find_receiver(endpoint)?;
    thread::settle();
    let outcome = kernel::with(|kernel| {
        let on = kernel.look_up(|objects, table| objects.waiter(table, notification))?;
        let objects = &mut kernel.objects;
        with_router(|router| router.receive_or_wait(server, from, on, objects))
            .map_err(|ReplyPending| Error::ReplyPending)
    })?;
    match outcome {
        EitherOutcome::Deliver { caller, badge } => {
            copy_message(caller, server);
            set_value(server, badge);
            Ok(())
        }
        EitherOutcome::Ready { bits } => {
            set_value(server, bits);
            Err(Error::Notified)
        }
        EitherOutcome::Block => thread::block(deadline()),
    }
}

pub fn reply() -> Result<(), Error> {
    let server = thread::current();
    check_capability(server)?;
    // The caller pays for the work up to here.
    thread::settle();
    let caller = with_router(|router| router.reply(server)).ok_or(Error::NoCaller)?;
    copy_message(server, caller);
    thread::wake(caller, Ok(()));
    Ok(())
}

pub fn reply_receive(handle: u64) -> Result<(), Error> {
    let server = thread::current();
    // Before replying, so that a bad handle changes nothing.
    let from = find_receiver(handle)?;
    check_capability(server)?;
    // The caller pays for the work up to here.
    thread::settle();
    let caller = with_router(|router| router.reply(server));
    if let Some(caller) = caller {
        copy_message(server, caller);
    }
    match (take_call(from), caller) {
        (Err(Blocked), Some(caller)) => hand_over(caller),
        (Err(Blocked), None) => thread::block(deadline()),
        (Ok(result), caller) => {
            if let Some(caller) = caller {
                thread::wake(caller, Ok(()));
            }
            result
        }
    }
}

pub fn notify(handle: u64) -> Result<(), Error> {
    let to = kernel::with(|k| k.look_up(|objects, table| objects.notifier(table, handle)))?;
    signal(to);
    Ok(())
}

/// Notifies a notification, unless it's gone.
pub fn signal(to: Notifier) {
    let woken = route(|router, objects| router.notify(to, objects));
    if let Some(Woken {
        thread,
        bits,
        received,
    }) = woken
    {
        set_value(thread, bits);
        let result = if received {
            Err(Error::Notified)
        } else {
            Ok(())
        };
        thread::wake(thread, result);
    }
}

pub fn wait(handle: u64) -> Result<(), Error> {
    let thread = thread::current();
    let outcome = kernel::with(|kernel| {
        let on = kernel.look_up(|objects, table| objects.waiter(table, handle))?;
        let objects = &mut kernel.objects;
        Ok(with_router(|router| router.wait(thread, on, objects)))
    })?;
    match outcome {
        WaitOutcome::Ready { bits } => {
            set_value(thread, bits);
            Ok(())
        }
        WaitOutcome::Block => thread::block(deadline()),
    }
}

/// Wakes the caller that would otherwise wait forever for a thread that ended.
pub fn thread_ended(objects: &mut Objects, thread: usize) {
    if let Some(caller) = with_router(|router| router.remove(thread, objects)) {
        thread::wake(caller, Err(Error::Disconnected));
    }
}

/// Wakes everyone who waits on an endpoint or notification that is going away.
pub fn object_destroyed(objects: &mut Objects, id: ObjectId) {
    while let Some(thread) = with_router(|router| router.release(id, objects)) {
        thread::wake(thread, Err(Error::Disconnected));
    }
}

/// Makes a blocked thread stop waiting. The caller must wake it.
pub fn cancel(thread: usize) {
    route(|router, objects| router.cancel(thread, objects));
}

/// When the current thread's syscall gives up.
fn deadline() -> u64 {
    // SAFETY: the thread is in an IPC syscall, so its frame is in place.
    match unsafe { (*thread::user_frame(thread::current())).r13 } >> 32 {
        0 => thread::NEVER,
        milliseconds => timer::after(milliseconds),
    }
}

struct Blocked;

/// Gives the current thread the next call, or marks it as waiting for one. In
/// that case the caller of this function must block it.
fn take_call(from: Receiver) -> Result<Wake, Blocked> {
    let server = thread::current();
    match route(|router, objects| router.receive(server, from, objects)) {
        Ok(ReceiveOutcome::Deliver { caller, badge }) => {
            copy_message(caller, server);
            set_value(server, badge);
            Ok(Ok(()))
        }
        Ok(ReceiveOutcome::Block) => Err(Blocked),
        Err(ReplyPending) => Ok(Err(Error::ReplyPending)),
    }
}

/// Blocks the current thread and lets `next` carry on.
fn hand_over(next: usize) -> Wake {
    thread::wake(next, Ok(()));
    if FAST_PATH.load(Ordering::Relaxed) {
        FAST_SWITCHES.fetch_add(1, Ordering::Relaxed);
        thread::block_and_run(next, deadline())
    } else {
        thread::block(deadline())
    }
}

fn find_receiver(handle: u64) -> Result<Receiver, Error> {
    kernel::with(|k| k.look_up(|objects, table| objects.receiver(table, handle)))
}

/// Refuses a message whose capability can't be sent, before anything happens.
fn check_capability(sender: usize) -> Result<(), Error> {
    // SAFETY: the thread is in an IPC syscall, so its frame is in place.
    let handle = unsafe { (*thread::user_frame(sender)).r12 };
    if handle == abi::NO_CAPABILITY {
        return Ok(());
    }
    kernel::with(|k| k.look_up(|_, table| table.grantable(handle))).map(|_| ())
}

/// Copies the message of one thread in an IPC syscall to another.
fn copy_message(from: usize, to: usize) {
    let (source, target): (*const TrapFrame, _) =
        (thread::user_frame(from), thread::user_frame(to));
    // SAFETY: both threads are in an IPC syscall, so their frames are in place,
    // and nothing holds a reference to them.
    unsafe {
        (*target).rsi = (*source).rsi;
        (*target).rdx = (*source).rdx;
        (*target).r10 = (*source).r10;
        (*target).r8 = (*source).r8;
        (*target).r9 = (*source).r9;
        let accepts = (*target).r13 & abi::ACCEPT_CAPABILITY != 0;
        let keep = Rights::from_bits((*source).r13 as u8);
        let handle = (*source).r12;
        (*target).r12 = if accepts && handle != abi::NO_CAPABILITY {
            copy_capability(from, handle, keep, to).unwrap_or(abi::NO_CAPABILITY)
        } else {
            abi::NO_CAPABILITY
        };
    }
}

/// Fails if the receiver's table is full, or if the capability is gone since
/// the sender blocked.
fn copy_capability(from: usize, handle: u64, keep: Rights, to: usize) -> Option<u64> {
    let (from, to) = (thread::program_of(from), thread::program_of(to));
    kernel::with(|kernel| {
        let capability = kernel.with_table(from.capabilities, |table| table.grantable(handle));
        let copy = capability.ok()?.copy(keep, 0).ok()?;
        kernel.insert(to.capabilities, copy).ok()
    })
}

/// Sets the register that returns a badge or notification bits.
fn set_value(thread: usize, value: u64) {
    // SAFETY: as in `copy_message`.
    unsafe { (*thread::user_frame(thread)).rdi = value };
}
