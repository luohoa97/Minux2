//! Several CPUs at once. Each part goes on for a while, because what it looks for
//! depends on what happens at the same moment. It all works on one CPU too.

use crate::{Grant, IPC, PROBE, Running, Tests, calls, check, fail, log, ok};
use abi::{Error, access, init, kind, rights};
use core::{
    cell::UnsafeCell,
    hint,
    sync::atomic::{AtomicBool, AtomicU64, Ordering::SeqCst},
};
use rt::{
    clock,
    loader::{WINDOW, write_shared},
    object::{
        Status, copy, cpu_time, delete, make, make_region, map, protect, reset, status, unmap,
    },
    syscall, yield_now,
};

/// How long each part takes, in milliseconds.
const PART: u64 = 3000;
/// More threads than this program itself has.
const HELPERS: usize = 3;
/// Next to the window that loading programs uses, so it has page tables.
const PAGE: u64 = WINDOW + abi::FRAME_SIZE;

pub fn stress(t: &mut Tests) {
    at_the_same_time(t);
    messages(t);
    unmapping(t);
    protecting(t);
    killing(t);
    counting(t);
}

/// How long CPUs work for a program is right for all its threads, also when they are gone.
fn counting(t: &mut Tests) {
    static END: AtomicU64 = AtomicU64::new(0);
    extern "C" fn helper(_: u64) -> ! {
        while clock() < END.load(SeqCst) {
            hint::spin_loop();
        }
        rt::exit(0)
    }
    let used = || ok(cpu_time(abi::OWN_THREAD));

    let start = used();
    rt::sleep(500);
    check(used() - start < 250_000, true);

    let region = ok(make_region(t.memory, 64));
    let start = used();
    END.store(clock() + 500, SeqCst);
    let helpers = help::<2>(region, helper);
    let first = helpers.threads[0];
    check(helpers.wait(), [Status::Exited(0); 2]);
    let all = used();
    // One CPU has time for one of them at once, and more may still do other things.
    check(all - start > 250_000, true);
    check(ok(cpu_time(first)) >= all, true);
    let blind = ok(copy(first, rights::WRITE, 0));
    check(cpu_time(blind), Err(Error::MissingRight));
    ok(delete(blind));
    helpers.destroy();
    check(used() >= all, true);
    check(cpu_time(first), Err(Error::BadHandle));
    ok(delete(region));
}

/// Threads of this program, with the same memory and capabilities.
pub struct Helpers<const N: usize> {
    region: u64,
    threads: [u64; N],
}

/// Runs `entry` with 0, 1 and so on. All memory is from `region`.
pub fn help<const N: usize>(region: u64, entry: extern "C" fn(u64) -> !) -> Helpers<N> {
    /// The stack is aligned as for a function that was called.
    #[repr(align(16))]
    struct Stacks(UnsafeCell<[[u8; 4096]; HELPERS]>);
    // SAFETY: each is only used by one thread.
    unsafe impl Sync for Stacks {}
    static STACKS: Stacks = Stacks(UnsafeCell::new([[0; 4096]; HELPERS]));

    const { assert!(N <= HELPERS) };
    let mut i = 0;
    let threads = [(); N].map(|()| {
        let thread = ok(make(region, kind::THREAD));
        let stack = STACKS.0.get() as u64 + 4096 * (i + 1) - 8;
        let arguments = [
            thread,
            init::SPACE,
            abi::OWN_TABLE,
            entry as usize as u64,
            stack,
            i,
        ];
        // SAFETY: the function only uses its own stack and what it may share.
        ok(unsafe { syscall(abi::START, arguments) });
        i += 1;
        thread
    });
    Helpers { region, threads }
}

impl<const N: usize> Helpers<N> {
    fn wait(&self) -> [Status; N] {
        self.threads.map(|thread| {
            loop {
                match ok(status(thread)) {
                    Status::Running => yield_now(),
                    status => return status,
                }
            }
        })
    }

    /// Ends them, whatever they are doing.
    pub fn destroy(self) {
        ok(reset(self.region));
        for thread in self.threads {
            ok(delete(thread));
        }
    }
}

/// Threads wait for each other without telling the kernel. That's only fast if each has
/// a CPU.
fn at_the_same_time(t: &mut Tests) {
    static THREADS: AtomicU64 = AtomicU64::new(0);
    static TURN: AtomicU64 = AtomicU64::new(0);
    static STOP: AtomicBool = AtomicBool::new(false);
    /// If threads share a CPU, one turn takes about as long as a tick of the timer.
    const TURNS: u64 = 4000;

    fn take_turns(me: u64) {
        let threads = THREADS.load(SeqCst);
        while !STOP.load(SeqCst) {
            let turn = TURN.load(SeqCst);
            if turn % threads == me {
                TURN.store(turn + 1, SeqCst);
            } else {
                hint::spin_loop();
            }
        }
    }
    extern "C" fn helper(i: u64) -> ! {
        take_turns(i + 1);
        rt::exit(0)
    }

    fn fast_enough<const N: usize>(region: u64) -> bool {
        THREADS.store(N as u64 + 1, SeqCst);
        TURN.store(0, SeqCst);
        STOP.store(false, SeqCst);
        let helpers = help::<N>(region, helper);
        let end = clock() + PART / 2;
        let fast = loop {
            let turn = TURN.load(SeqCst);
            if turn >= TURNS {
                break true;
            }
            if turn.is_multiple_of(N as u64 + 1) {
                TURN.store(turn + 1, SeqCst);
                if clock() >= end {
                    break false;
                }
            } else {
                hint::spin_loop();
            }
        };
        STOP.store(true, SeqCst);
        check(helpers.wait(), [Status::Exited(0); N]);
        Helpers::destroy(helpers);
        fast
    }

    let region = ok(make_region(t.memory, 64));
    let tests = [fast_enough::<1>, fast_enough::<2>, fast_enough::<3>];
    let threads = 1 + tests.into_iter().take_while(|test| test(region)).count();
    log!("threads that ran at the same time: {threads}");
}

/// The usual test with two servers and four clients, many times.
fn messages(t: &mut Tests) {
    let end = clock() + PART;
    let mut rounds = 0;
    while clock() < end && rounds < 40 {
        calls::replies(t);
        rounds += 1;
    }
    log!("messages: {rounds} rounds");
}

/// Threads read a page on other CPUs while it goes away. From then on, none may see what
/// its memory is used for next.
fn unmapping(t: &mut Tests) {
    static READING: AtomicU64 = AtomicU64::new(0);
    const BEFORE: u8 = 1;
    const AFTER: u8 = 2;

    extern "C" fn read(_: u64) -> ! {
        let mut first = true;
        loop {
            // SAFETY: this ends the thread when the page goes away, which is the point.
            let byte = unsafe { (PAGE as *const u8).read_volatile() };
            if byte != BEFORE {
                rt::exit(byte.into());
            }
            if first {
                READING.fetch_add(1, SeqCst);
                first = false;
            }
        }
    }

    let region = ok(make_region(t.memory, 64));
    let frame = ok(make(t.memory, kind::FRAME));
    let end = clock() + PART;
    let mut rounds = 0;
    while clock() < end {
        ok(write_shared(init::SPACE, frame, &[BEFORE]));
        READING.store(0, SeqCst);
        // SAFETY: nothing else uses this address.
        ok(unsafe { map(init::SPACE, frame, PAGE, access::READ) });
        let helpers = help::<HELPERS>(region, read);
        while READING.load(SeqCst) != HELPERS as u64 {
            yield_now();
        }
        // SAFETY: only the threads that expect it use the page.
        ok(unsafe { unmap(init::SPACE, PAGE) });
        ok(write_shared(init::SPACE, frame, &[AFTER]));
        for status in helpers.wait() {
            let Status::Killed {
                vector: 14,
                address: PAGE,
                ..
            } = status
            else {
                fail(format_args!("a thread kept the page: {status:?}"));
            };
        }
        helpers.destroy();
        rounds += 1;
    }
    log!("unmapping: {rounds} rounds");
}

/// Threads write to a page on other CPUs until that isn't allowed any more. From then on,
/// it must not change.
fn protecting(t: &mut Tests) {
    static WRITING: AtomicU64 = AtomicU64::new(0);

    extern "C" fn write(i: u64) -> ! {
        let mut value = 0_u64;
        loop {
            // SAFETY: this ends the thread once the page is read-only, which is the point.
            unsafe { (PAGE as *mut u64).add(i as usize).write_volatile(value) };
            if value == 0 {
                WRITING.fetch_add(1, SeqCst);
            }
            value += 1;
        }
    }
    let values = || {
        // SAFETY: the page is mapped, and only the kernel's word counts on who writes.
        [0, 1, 2].map(|i| unsafe { (PAGE as *const u64).add(i).read_volatile() })
    };

    let region = ok(make_region(t.memory, 64));
    let frame = ok(make(t.memory, kind::FRAME));
    // SAFETY: nothing else uses this address.
    ok(unsafe { map(init::SPACE, frame, PAGE, access::READ_WRITE) });
    let end = clock() + PART;
    let mut rounds = 0;
    while clock() < end {
        WRITING.store(0, SeqCst);
        let helpers = help::<HELPERS>(region, write);
        while WRITING.load(SeqCst) != HELPERS as u64 {
            yield_now();
        }
        // SAFETY: only the threads that expect it use the page.
        ok(unsafe { protect(init::SPACE, PAGE, 1, access::READ) });
        let before = values();
        for status in helpers.wait() {
            check(matches!(status, Status::Killed { vector: 14, .. }), true);
        }
        check(values(), before);
        helpers.destroy();
        // SAFETY: as above.
        ok(unsafe { protect(init::SPACE, PAGE, 1, access::READ_WRITE) });
        rounds += 1;
    }
    // SAFETY: nothing uses it any more.
    ok(unsafe { unmap(init::SPACE, PAGE) });
    log!("protecting: {rounds} rounds");
}

/// Programs get killed at any moment, and their memory goes to the next ones. Others
/// check meanwhile that nobody touches their registers.
fn killing(t: &mut Tests) {
    /// Arguments of the probe.
    const BUSY: u64 = 10;
    const CRASH: u64 = 5;
    const REGISTERS: u64 = 101;
    const NO_GRANTS: &[Grant] = &[];

    let endpoint = ok(make(t.memory, kind::ENDPOINT));
    let mut witnesses = [0, 1].map(|i| t.start(PROBE, REGISTERS + i, NO_GRANTS));
    let end = clock() + PART;
    let (mut rounds, mut checks) = (0_usize, 0);
    while clock() < end {
        let mut victims: [Running; 5] = [
            t.start(IPC, calls::SERVE, &[calls::receive(endpoint)]),
            t.start(IPC, calls::CLIENT, &[calls::send(endpoint, 1)]),
            t.start(PROBE, BUSY, NO_GRANTS),
            t.start(IPC, calls::CLIENT, &[calls::send(endpoint, 2)]),
            t.start(PROBE, CRASH, NO_GRANTS),
        ];
        // Another moment and another order each time.
        for _ in 0..rounds % 13 {
            yield_now();
        }
        victims.rotate_left(rounds % 5);
        for victim in victims {
            t.destroy(victim);
        }
        for (i, witness) in (0..).zip(&mut witnesses) {
            if ok(status(witness.child.thread)) != Status::Running {
                check(t.wait(*witness), Status::Exited(0));
                *witness = t.start(PROBE, REGISTERS + i, NO_GRANTS);
                checks += 1;
            }
        }
        rounds += 1;
    }
    for witness in witnesses {
        check(t.wait(witness), Status::Exited(0));
    }
    // Everything came back, and still works.
    calls::replies(t);
    check(
        make_region(t.memory, u64::MAX),
        Err::<u64, _>(Error::OutOfMemory),
    );
    log!("killing: {rounds} rounds, {checks} checks of registers");
}
