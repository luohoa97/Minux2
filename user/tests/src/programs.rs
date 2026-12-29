//! Programs run, end, misbehave and give back their memory.

use crate::{Grant, PROBE, Tests, check, fail, log, ok};
use abi::{Error, init, kind, rights};
use rt::{
    loader::{Child, LoadError},
    object::{Status, make, make_region, reset},
    yield_now,
};

const LOG: Grant = (init::LOG, rights::WRITE, 0);

pub fn run_and_end(t: &mut Tests) {
    check(t.run(PROBE, 16, &[LOG]), Status::Exited(0));
    // Without the capability, the same program can't print.
    check(t.run(PROBE, 16, &[]), Status::Exited(1));
    check(t.run(PROBE, 16, &[(init::LOG, 0, 0)]), Status::Exited(1));
    check(t.run(PROBE, 14, &[]), Status::Exited(0));
    check(t.run(PROBE, 0, &[]), Status::Exited(7));
    check(t.run(PROBE, 9, &[LOG]), Status::Exited(0));
    check(t.run(PROBE, 13, &[]), Status::Exited(0));
}

/// Each argument makes the probe break a rule. It must be killed for exactly
/// that, and everything else must carry on.
pub fn faults(t: &mut Tests) {
    const INVALID_OPCODE: u64 = 6;
    const PROTECTION: u64 = 13;
    const PAGE_FAULT: u64 = 14;
    // Bits of a page fault's error code.
    const PRESENT: u64 = 1;
    const WRITE: u64 = 2;
    const USER: u64 = 4;
    const EXECUTE: u64 = 16;
    // An IDT entry's number, in a protection fault's error code.
    const IDT: u64 = 2;

    for (argument, expected) in [
        (1, (PAGE_FAULT, PRESENT | USER)),
        (2, (PAGE_FAULT, PRESENT | WRITE | USER)),
        (3, (PAGE_FAULT, PRESENT | USER | EXECUTE)),
        (4, (PROTECTION, 0)),
        (5, (INVALID_OPCODE, 0)),
        (6, (PROTECTION, 32 << 3 | IDT)),
        (7, (PROTECTION, 0)),
        (8, (0, 0)),
        (11, (PAGE_FAULT, WRITE | USER)),
        (15, (PROTECTION, 0)),
    ] {
        let status = t.run(PROBE, argument, &[LOG]);
        log!("probe {argument}: {status:x?}");
        let Status::Killed { vector, error, .. } = status else {
            fail(format_args!("it got away with that"));
        };
        check((vector, error), expected);
    }
    // Pushing to an impossible stack pointer is a stack fault on real CPUs and a
    // page fault in QEMU's emulator, so only check that it ends the program.
    let status = t.run(PROBE, 12, &[LOG]);
    check(matches!(status, Status::Killed { .. }), true);
    // Reading kernel memory reports the address, so check one of those.
    let status = t.run(PROBE, 1, &[]);
    let kernel = 0xffff_ffff_8000_0000;
    check(
        matches!(status, Status::Killed { address, .. } if address == kernel),
        true,
    );
}

/// A program that never makes a syscall must not stop anything else.
pub fn preempt(t: &mut Tests) {
    let busy = t.start(PROBE, 10, &[]);
    // Each of these comes back only because the busy program is interrupted.
    for _ in 0..10 {
        yield_now();
    }
    check(t.run(PROBE, 0, &[]), Status::Exited(7));
    t.destroy(busy);
}

pub fn sse(t: &mut Tests) {
    let running = [101, 102, 103].map(|argument| t.start(PROBE, argument, &[]));
    for running in running {
        check(t.wait(running), Status::Exited(0));
    }
}

pub fn thread_pointers(t: &mut Tests) {
    let running = [201, 202, 203].map(|argument| t.start(PROBE, argument, &[]));
    for running in running {
        check(t.wait(running), Status::Exited(0));
    }
    // A new program starts without one, so reading through it faults at zero.
    let status = t.run(PROBE, 17, &[]);
    let expected = Status::Killed {
        vector: 14,
        error: 4,
        address: 0,
    };
    check(status, expected);
}

/// Programs that exit, are killed or don't fit must give back everything.
pub fn reuse(t: &mut Tests) {
    // This region has room for one program at a time.
    for _ in 0..100 {
        check(t.run(PROBE, 0, &[]), Status::Exited(7));
        let status = t.run(PROBE, 5, &[]);
        check(matches!(status, Status::Killed { .. }), true);
    }
    // One that doesn't fit fails halfway, over and over.
    let small = ok(make_region(t.memory, 20));
    for _ in 0..50 {
        let result = Child::load(init::SPACE, small, PROBE);
        check(result, Err(LoadError::Kernel(Error::OutOfMemory)));
        ok(reset(small));
    }
    // Threads run out before memory does.
    let threads = ok(make_region(t.memory, 300));
    let mut made = 0;
    let error = loop {
        match make(threads, kind::THREAD) {
            Ok(handle) => {
                made += 1;
                ok(rt::object::delete(handle));
            }
            Err(error) => break error,
        }
    };
    check(error, Error::TooManyThreads);
    log!("{made} more threads fit");
    ok(reset(threads));
    ok(make(threads, kind::THREAD));
}

pub fn bad_files(t: &mut Tests) {
    let region = ok(make_region(t.memory, 64));
    for file in [&b""[..], &[0; 100], &PROBE[..PROBE.len() / 2]] {
        let result = Child::load(init::SPACE, region, file);
        check(result, Err(LoadError::BadProgram));
    }
}
