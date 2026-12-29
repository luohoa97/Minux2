//! Who gets a CPU when all of them are busy, and how soon.

use crate::{PROBE, Running, Tests, check, cores::help, log, ok};
use abi::{Error, NO_CAPABILITY, OWN_THREAD, init, kind, rights, urgency};
use core::{
    arch::x86_64::_rdtsc,
    sync::atomic::{AtomicU64, Ordering::SeqCst},
};
use rt::{
    Notification, clock,
    object::{copy, cpu_time, delete, make, make_region, narrow, set_urgency},
    sleep,
};

/// Uses all the CPU time it gets.
const BUSY: u64 = 10;
/// More than there are CPUs.
const PROGRAMS: usize = 6;

fn cycles() -> u64 {
    // SAFETY: every CPU that the kernel supports has this counter.
    unsafe { _rdtsc() }
}

/// How long something took, many times, in microseconds.
struct Times {
    all: [u64; Self::COUNT],
}

impl Times {
    const COUNT: usize = 100;

    fn measure(per_millisecond: u64, mut f: impl FnMut() -> u64) -> Self {
        let mut all = [0; Self::COUNT];
        for time in &mut all {
            *time = f() * 1000 / per_millisecond;
        }
        all.sort_unstable();
        Self { all }
    }

    fn median(&self) -> u64 {
        self.all[Self::COUNT / 2]
    }

    fn most(&self) -> u64 {
        self.all[Self::COUNT * 95 / 100]
    }
}

pub fn busy(t: &mut Tests) {
    /// Passes notifications on.
    extern "C" fn echo(_: u64) -> ! {
        let [from, to] = [0, 1].map(|i| Notification(HANDLES[i].load(SeqCst)));
        loop {
            ok(from.wait());
            ok(to.notify());
        }
    }
    static HANDLES: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

    let (start, since) = (clock(), cycles());
    sleep(500);
    let per_millisecond = (cycles() - since) / (clock() - start);

    let ends = [0, 1].map(|i| {
        let notification = ok(make(t.memory, kind::NOTIFICATION));
        let end = ok(copy(notification, rights::SEND | rights::RECV, 1));
        HANDLES[i].store(end, SeqCst);
        Notification(end)
    });
    let region = ok(make_region(t.memory, 64));
    let helper = help::<1>(region, echo);

    let programs: [Running; PROGRAMS] = [(); PROGRAMS].map(|()| t.start(PROBE, BUSY, &[]));
    sleep(200);

    let answers = Times::measure(per_millisecond, || {
        sleep(10);
        let start = cycles();
        ok(ends[0].notify());
        ok(ends[1].wait());
        cycles() - start
    });
    log!(
        "an answer took {} us, or {} at worst",
        answers.median(),
        answers.most()
    );
    // Less than one turn of a busy program. A slow computer can delay some of them.
    check(answers.median() < 5000, true);
    let sleeps = Times::measure(per_millisecond, || {
        let start = cycles();
        sleep(10);
        cycles() - start
    });
    log!(
        "10 ms of sleep took {} us, or {} at worst",
        sleeps.median(),
        sleeps.most()
    );
    // Up to two ticks of the clock are normal.
    check(sleeps.median() < 25_000, true);

    let shares = |time| {
        let used = || programs.map(|program| ok(cpu_time(program.child.thread)));
        let before = used();
        sleep(time);
        let mut shares = used();
        for (share, before) in shares.iter_mut().zip(before) {
            *share -= before;
        }
        shares
    };
    let equal = shares(3000);
    let (least, most) = equal.iter().fold((u64::MAX, 0), |(least, most), share| {
        (least.min(*share), most.max(*share))
    });
    log!("busy programs got from {least} to {most} us");
    check(least * 10 > most * 8, true);

    // One in the background gets little, but not nothing, and the most urgent one the most.
    let set = |i: usize, level| {
        ok(set_urgency(programs[i].child.thread, level, init::URGENCY));
    };
    set(0, urgency::BACKGROUND);
    set(1, urgency::HIGHEST);
    let unequal = shares(3000);
    log!("with different urgencies, they got {unequal:?} us");
    check(unequal[0] > 0, true);
    for normal in &unequal[2..] {
        check(unequal[0] < *normal && *normal < unequal[1], true);
    }

    helper.destroy();
    for program in programs {
        t.destroy(program);
    }
}

/// Programs can only make threads less urgent, unless they have a capability for more.
pub fn urgencies(t: &mut Tests) {
    let set = |level, allowed| set_urgency(OWN_THREAD, level, allowed);
    // It starts out as normal.
    for allowed in [NO_CAPABILITY, init::DMA] {
        check(set(urgency::HIGH, allowed), Err(Error::BadHandle));
    }
    check(
        set(urgency::HIGHEST + 1, init::URGENCY),
        Err(Error::BadArgument),
    );
    check(set(u64::MAX, init::URGENCY), Err(Error::BadArgument));
    let blind = ok(copy(init::URGENCY, rights::READ, 0));
    check(set(urgency::HIGH, blind), Err(Error::MissingRight));

    // A capability can be for less than all of them.
    let some = ok(narrow(init::URGENCY, urgency::BACKGROUND, urgency::HIGH));
    check(set(urgency::HIGHEST, some), Err(Error::BadHandle));
    check(narrow(some, 0, urgency::HIGHEST), Err(Error::BadArgument));
    ok(set(urgency::HIGH, some));

    // A new thread has what its maker has, and may only get less.
    let thread = ok(make(t.memory, kind::THREAD));
    ok(set(urgency::NORMAL, NO_CAPABILITY));
    ok(set_urgency(thread, urgency::HIGH, NO_CAPABILITY));
    let other = |level| set_urgency(thread, level, NO_CAPABILITY);
    check(other(urgency::HIGHEST), Err(Error::BadHandle));
    ok(other(urgency::BACKGROUND));
    check(other(urgency::NORMAL), Err(Error::BadHandle));
    let blind = ok(copy(thread, rights::READ, 0));
    let result = set_urgency(blind, urgency::BACKGROUND, NO_CAPABILITY);
    check(result, Err(Error::MissingRight));

    // Giving it up is for good.
    ok(set(urgency::BACKGROUND, NO_CAPABILITY));
    check(set(urgency::NORMAL, NO_CAPABILITY), Err(Error::BadHandle));
    ok(delete(thread));
}
