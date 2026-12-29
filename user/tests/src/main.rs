//! Runs instead of init, to test the kernel from userspace. The argument picks a
//! test. Exit code 0 means that it passed.

#![no_std]
#![no_main]

mod calls;
mod cores;
mod faults;
mod memory;
mod programs;
mod turns;

use abi::{Error, init, kind, rights};
use core::{fmt::Debug, panic::Location};
use rt::{
    Log, Notification,
    loader::{Child, WINDOW, add_tables},
    object::{Status, copy, make, make_region, reset, status, watch},
    yield_now,
};

rt::entry!(main);

const LOG: Log = Log(init::LOG);
const PROBE: &[u8] = include_bytes!(env!("PROGRAM_PROBE"));
const IPC: &[u8] = include_bytes!(env!("PROGRAM_IPC"));

/// Prints a line.
#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => {
        let _ = $crate::LOG.line(format_args!($($arg)*));
    };
}

fn main(argument: usize) -> u64 {
    let regions = argument as u64 >> 32 & 0xffff;
    let (files, test) = (argument as u64 >> 48, argument as u32);
    let mut t = Tests::new(regions);
    match test {
        1 => programs::run_and_end(&mut t),
        2 => programs::faults(&mut t),
        3 => programs::preempt(&mut t),
        4 => programs::sse(&mut t),
        5 => programs::reuse(&mut t),
        6 => programs::bad_files(&mut t),
        7 => programs::thread_pointers(&mut t),
        8 => programs::second_thread(&mut t),
        10 => calls::replies(&mut t),
        11 => calls::death(&mut t),
        12 => calls::rules(&mut t),
        13 => calls::notify(&mut t),
        14 => calls::send_capabilities(&mut t),
        15 => calls::time_limits(&mut t),
        20 => memory::capabilities(&mut t),
        21 => memory::regions(&mut t),
        22 => memory::mappings(&mut t),
        23 => memory::devices(&mut t),
        24 => memory::screen(&mut t),
        25 => memory::files(&mut t, init::FIRST_REGION + regions, files),
        26 => memory::registers(&mut t),
        27 => faults::page_faults(&mut t),
        30 => cores::stress(&mut t),
        31 => turns::busy(&mut t),
        32 => turns::urgencies(&mut t),
        _ => return 1,
    }
    log!("all as expected");
    0
}

/// Fails the test unless both are equal.
#[track_caller]
fn check<T: PartialEq + Debug>(got: T, expected: T) {
    if got != expected {
        fail(format_args!("got {got:?}, expected {expected:?}"));
    }
}

#[track_caller]
fn ok<T, E: Debug>(result: Result<T, E>) -> T {
    match result {
        Ok(value) => value,
        Err(error) => fail(format_args!("{error:?}")),
    }
}

#[track_caller]
fn fail(why: core::fmt::Arguments) -> ! {
    let _ = LOG.line(format_args!("FAILED at {}: {why}", Location::caller()));
    rt::exit(1)
}

/// How many programs can be loaded at once.
const PROGRAMS: usize = 8;
const PROGRAM_FRAMES: u64 = 64 + abi::TABLE_FRAMES;

struct Tests {
    /// Memory for everything but the programs.
    memory: u64,
    /// One region for each program that can run.
    regions: [Option<u64>; PROGRAMS],
    events: u64,
    /// The same notification, with a badge.
    ended: u64,
}

/// A program that was started.
#[derive(Clone, Copy)]
struct Running {
    region: u64,
    child: Child,
}

/// A capability to give a program: a handle, rights and a badge.
type Grant = (u64, u8, u64);

impl Tests {
    fn new(regions: u64) -> Self {
        let handles = init::FIRST_REGION..init::FIRST_REGION + regions;
        let size = PROGRAMS as u64 * PROGRAM_FRAMES + 3000;
        let memory = { handles }.find_map(|region| make_region(region, size).ok());
        let memory = ok(memory.ok_or(Error::OutOfMemory));
        ok(add_tables(memory, init::SPACE, WINDOW));
        let events = ok(make(memory, kind::NOTIFICATION));
        Self {
            memory,
            regions: [(); PROGRAMS].map(|()| Some(ok(make_region(memory, PROGRAM_FRAMES)))),
            ended: ok(copy(events, rights::SEND, 1)),
            events,
        }
    }

    /// Loads and starts a program in a region of its own.
    #[track_caller]
    fn start(&mut self, file: &[u8], argument: u64, grants: &[Grant]) -> Running {
        let region = self.regions.iter_mut().find_map(Option::take);
        let region = ok(region.ok_or("too many programs"));
        let child = ok(Child::load(init::SPACE, region, file));
        for (i, &(handle, keep, badge)) in (0..).zip(grants) {
            check(child.grant(handle, keep, badge), Ok(i));
        }
        ok(watch(child.thread, self.ended));
        ok(child.start(argument));
        Running { region, child }
    }

    /// Waits for a program to end, and takes back its memory.
    #[track_caller]
    fn wait(&mut self, running: Running) -> Status {
        loop {
            let status = ok(status(running.child.thread));
            if status != Status::Running {
                self.destroy(running);
                return status;
            }
            ok(Notification(self.events).wait());
        }
    }

    /// Ends a program, whatever it is doing.
    #[track_caller]
    fn destroy(&mut self, running: Running) {
        ok(running.child.forget());
        ok(reset(running.region));
        let slot = self.regions.iter_mut().find(|r| r.is_none());
        *slot.expect("this one was taken") = Some(running.region);
    }

    #[track_caller]
    fn run(&mut self, file: &[u8], argument: u64, grants: &[Grant]) -> Status {
        let running = self.start(file, argument, grants);
        self.wait(running)
    }
}

/// Lets every other program run until it blocks. None of them compute for long.
fn let_others_run() {
    for _ in 0..50 {
        yield_now();
    }
}
