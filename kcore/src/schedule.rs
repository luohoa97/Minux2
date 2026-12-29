//! Whose turn it is on a CPU.
//!
//! Every thread has a time, which goes up while a CPU works for it. The one that is
//! furthest behind is next, so all that want a CPU get the same share. For a thread with
//! a higher [`Urgency`] it goes up more slowly, which makes its share larger. That never
//! stops the others, because its time still goes up.
//!
//! A thread that slept wakes up a little behind those that didn't. So it runs right away,
//! and programs that react to people do that quickly without anyone having to know which
//! ones they are. It doesn't collect more than that, however long it sleeps.
//!
//! A server works at the urgency of whoever waits for its answer, if that is better than
//! its own, and its work counts for both.
//!
//! Like [`crate::ipc`], this only decides. Threads are numbers below `THREADS`. Times are
//! in cycles of the CPU, for a thread with the lowest urgency.

/// How large a thread's share is, compared to others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Urgency(u8);

impl Urgency {
    pub const NORMAL: Self = Self(abi::urgency::NORMAL as u8);
    const HIGHEST: u8 = abi::urgency::HIGHEST as u8;

    pub const fn new(level: u64) -> Option<Self> {
        if level <= Self::HIGHEST as u64 {
            Some(Self(level as u8))
        } else {
            None
        }
    }

    /// How much a thread's time goes up. Each level gets four times the share of the one
    /// below. Work never counts as nothing.
    const fn scale(self, cycles: u64) -> u64 {
        cycles.div_ceil(1 << (2 * self.0))
    }
}

/// How far behind a thread can be when it wakes up. With normal urgency, that's enough to
/// work for about 20 ms before those that never sleep get their turn.
const CREDIT: u64 = 1 << 24;
/// How far ahead a thread can get. It would do so where there are more CPUs than threads,
/// and then had to wait for all of that once there are more threads.
const LEAD: u64 = 1 << 27;
/// How far a thread must be ahead before one that wakes up takes its CPU. Without this,
/// two could take it from each other all the time.
const MARGIN: u64 = 1 << 21;
/// How far a thread that lets others go first can fall back at once. This is about what it
/// uses until the timer interrupts it.
const TURN: u64 = 1 << 23;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
enum Place {
    /// Doesn't want a CPU.
    Away,
    /// Waits for one.
    Ready,
    /// Has one.
    Running,
}

#[derive(Clone, Copy)]
struct Entry {
    time: u64,
    urgency: Urgency,
    place: Place,
}

/// Whom each server works for: the thread that waits for its answer.
pub trait Callers {
    fn caller(&self, server: usize) -> Option<usize>;
}

pub struct Schedule<const THREADS: usize> {
    entries: [Entry; THREADS],
    /// Those that aren't [`Place::Away`], in no order. Only the first `count` mean anything.
    present: [usize; THREADS],
    count: usize,
    ready: usize,
    /// The time of the one that is furthest behind among those. It never goes back.
    floor: u64,
}

impl<const THREADS: usize> Schedule<THREADS> {
    pub const fn new() -> Self {
        Self {
            entries: [Entry {
                time: 0,
                urgency: Urgency::NORMAL,
                place: Place::Away,
            }; THREADS],
            present: [0; THREADS],
            count: 0,
            ready: 0,
            floor: 0,
        }
    }

    /// How many threads wait for a CPU.
    pub fn ready(&self) -> usize {
        self.ready
    }

    pub fn urgency(&self, thread: usize) -> Urgency {
        self.entries[thread].urgency
    }

    pub fn set_urgency(&mut self, thread: usize, urgency: Urgency) {
        self.entries[thread].urgency = urgency;
    }

    /// Prepares the number of a new thread. It's as urgent as the one that made it, and its
    /// time goes on from there, so nobody gets more by starting new threads.
    pub fn create(&mut self, thread: usize, maker: usize) {
        assert!(self.entries[thread].place == Place::Away);
        let Entry { time, urgency, .. } = self.entries[maker];
        self.entries[thread] = Entry {
            time,
            urgency,
            place: Place::Away,
        };
    }

    /// A new thread wants a CPU for the first time.
    pub fn start(&mut self, thread: usize) {
        self.arrive(thread, self.floor);
    }

    /// The same for one that slept.
    pub fn wake(&mut self, thread: usize) {
        self.arrive(thread, self.floor.saturating_sub(CREDIT));
    }

    fn arrive(&mut self, thread: usize, earliest: u64) {
        let entry = &mut self.entries[thread];
        assert!(entry.place == Place::Away, "it's there already");
        entry.time = entry.time.max(earliest);
        entry.place = Place::Ready;
        self.present[self.count] = thread;
        self.count += 1;
        self.ready += 1;
    }

    /// A CPU runs the thread now.
    pub fn run(&mut self, thread: usize) {
        assert!(self.entries[thread].place == Place::Ready);
        self.entries[thread].place = Place::Running;
        self.ready -= 1;
    }

    /// The CPU does something else now, but the thread isn't done.
    pub fn stop(&mut self, thread: usize) {
        assert!(self.entries[thread].place == Place::Running);
        self.entries[thread].place = Place::Ready;
        self.ready += 1;
    }

    /// The thread sleeps or ended.
    pub fn leave(&mut self, thread: usize) {
        match self.entries[thread].place {
            Place::Away => return,
            Place::Ready => self.ready -= 1,
            Place::Running => {}
        }
        self.entries[thread].place = Place::Away;
        let present = &self.present[..self.count];
        let at = present.iter().position(|other| *other == thread);
        let at = at.expect("all but those that are away are in the list");
        self.count -= 1;
        self.present[at] = self.present[self.count];
    }

    /// A CPU worked for the thread. That counts for everyone who waits for its answer too.
    pub fn charge(&mut self, thread: usize, cycles: u64, callers: &impl Callers) {
        let most = self.floor.saturating_add(LEAD);
        let mut next = Some(thread);
        // Nobody waits for themselves, so this ends before that.
        for _ in 0..THREADS {
            let Some(thread) = next else { break };
            let entry = &mut self.entries[thread];
            let time = entry.time.saturating_add(entry.urgency.scale(cycles));
            entry.time = time.min(most);
            next = callers.caller(thread);
        }
        self.raise_floor();
    }

    fn raise_floor(&mut self) {
        let present = self.present[..self.count].iter();
        let last = present.map(|thread| self.entries[*thread].time).min();
        self.floor = self.floor.max(last.unwrap_or(0));
    }

    /// The thread lets those that wait go first, but only by about one turn. So does everyone
    /// who waits for its answer, because it would still have their place otherwise.
    pub fn yield_turn(&mut self, thread: usize, callers: &impl Callers) {
        let ready = self.ready_threads();
        let Some(last) = ready.map(|other| self.entries[other].time).max() else {
            return;
        };
        let furthest = self.floor.saturating_add(LEAD);
        let mut next = Some(thread);
        for _ in 0..THREADS {
            let Some(thread) = next else { break };
            let time = &mut self.entries[thread].time;
            let most = time.saturating_add(TURN).min(furthest);
            *time = (*time).max(last.saturating_add(1).min(most));
            next = callers.caller(thread);
        }
    }

    fn ready_threads(&self) -> impl Iterator<Item = usize> {
        let present = self.present[..self.count].iter().copied();
        present.filter(|thread| self.entries[*thread].place == Place::Ready)
    }

    /// The thread that should get the next free CPU.
    pub fn next(&self, callers: &impl Callers) -> Option<usize> {
        let mut best = None;
        for thread in self.ready_threads() {
            let rank = self.rank(thread, callers);
            if best.is_none_or(|(_, highest)| rank < highest) {
                best = Some((thread, rank));
            }
        }
        best.map(|(thread, _)| thread)
    }

    /// Whether a waiting thread should have the CPU of a running one, now that the timer
    /// interrupted it.
    pub fn is_before(&self, waiting: usize, running: usize, callers: &impl Callers) -> bool {
        self.rank(waiting, callers) < self.rank(running, callers)
    }

    /// Whether it should have that even before.
    pub fn preempts(&self, waiting: usize, running: usize, callers: &impl Callers) -> bool {
        let (waiting, _) = self.rank(waiting, callers);
        waiting.saturating_add(MARGIN) <= self.rank(running, callers).0
    }

    /// Which of these running threads can wait best.
    pub fn last(
        &self,
        threads: impl Iterator<Item = usize>,
        callers: &impl Callers,
    ) -> Option<usize> {
        threads.max_by_key(|thread| self.rank(*thread, callers))
    }

    /// The lowest goes first: whoever is furthest behind, and then the more urgent one.
    fn rank(&self, thread: usize, callers: &impl Callers) -> (u64, u8) {
        let own = |thread: usize| {
            let Entry { time, urgency, .. } = self.entries[thread];
            (time, Urgency::HIGHEST - urgency.0)
        };
        let mut rank = own(thread);
        let mut next = callers.caller(thread);
        for _ in 0..THREADS {
            let Some(caller) = next else { break };
            rank = rank.min(own(caller));
            next = callers.caller(caller);
        }
        rank
    }
}

impl<const THREADS: usize> Default for Schedule<THREADS> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whom each thread works for.
    impl<const N: usize> Callers for [Option<usize>; N] {
        fn caller(&self, server: usize) -> Option<usize> {
            self[server]
        }
    }

    const NOBODY: [Option<usize>; 8] = [None; 8];
    /// About what a CPU does between two interrupts of the timer.
    const TICK: u64 = 30_000_000;

    /// Threads with these urgencies that all want a CPU.
    fn busy(levels: &[u64]) -> Schedule<8> {
        let mut schedule = Schedule::new();
        for (thread, level) in levels.iter().enumerate() {
            schedule.set_urgency(thread, Urgency::new(*level).unwrap());
            schedule.start(thread);
        }
        schedule
    }

    /// Lets CPUs run them for a while. Returns how many ticks each one got.
    fn run(schedule: &mut Schedule<8>, cpus: usize, ticks: usize) -> [usize; 8] {
        let mut got = [0; 8];
        for _ in 0..ticks {
            let mut running = [None; 8];
            for running in &mut running[..cpus] {
                *running = schedule.next(&NOBODY);
                running.inspect(|thread| schedule.run(*thread));
            }
            for thread in running.into_iter().flatten() {
                schedule.charge(thread, TICK, &NOBODY);
                schedule.stop(thread);
                got[thread] += 1;
            }
        }
        got
    }

    #[test]
    fn equal_threads_get_equal_shares() {
        let mut schedule = busy(&[1; 6]);
        let got = run(&mut schedule, 4, 600);
        assert!(got[..6].iter().all(|ticks| (398..=402).contains(ticks)));
    }

    #[test]
    fn nobody_starves() {
        let mut schedule = busy(&[0, 1, 2, 3, 3]);
        let got = run(&mut schedule, 1, 1490);
        // Shares of 1, 4, 16, 64 and 64.
        for (ticks, share) in got.into_iter().zip([1, 4, 16, 64, 64]) {
            assert!(ticks.abs_diff(share * 10) <= share.max(3), "{got:?}");
        }
    }

    #[test]
    fn whoever_wakes_up_goes_first() {
        let mut schedule = busy(&[1, 1, 1]);
        run(&mut schedule, 1, 300);
        // This one hasn't done anything so far.
        schedule.wake(3);
        assert_eq!(schedule.next(&NOBODY), Some(3));
        for running in 0..3 {
            assert!(schedule.preempts(3, running, &NOBODY));
        }
        // But not for long.
        schedule.run(3);
        schedule.charge(3, 4 * TICK, &NOBODY);
        schedule.stop(3);
        assert_ne!(schedule.next(&NOBODY), Some(3));
    }

    #[test]
    fn being_alone_costs_little_later() {
        // Both have a CPU of their own for a long time, and the first one's time goes
        // up faster.
        let mut schedule = busy(&[0, 2]);
        run(&mut schedule, 2, 100_000);
        schedule.create(2, 1);
        schedule.start(2);
        let got = run(&mut schedule, 1, 400);
        assert!(got[0] > 0, "{got:?}");
    }

    #[test]
    fn a_server_is_as_urgent_as_its_caller() {
        let mut schedule = busy(&[1, 1, 3]);
        run(&mut schedule, 1, 100);
        // 2 calls 1, which has just used a CPU for long.
        schedule.charge(1, 4 * TICK, &NOBODY);
        assert_eq!(schedule.next(&NOBODY), Some(2));
        schedule.leave(2);
        let mut callers = NOBODY;
        assert_eq!(schedule.next(&callers), Some(0));
        callers[1] = Some(2);
        assert_eq!(schedule.next(&callers), Some(1));
        // And that counts for both.
        let before = [1, 2].map(|thread| schedule.entries[thread].time);
        schedule.charge(1, TICK, &callers);
        for (thread, before) in [1, 2].into_iter().zip(before) {
            assert!(schedule.entries[thread].time > before);
        }
    }

    #[test]
    fn who_yields_goes_last() {
        let mut schedule = busy(&[1, 1, 1]);
        let mut order = [0; 9];
        for turn in &mut order {
            let thread = schedule.next(&NOBODY).unwrap();
            schedule.run(thread);
            schedule.charge(thread, 1000, &NOBODY);
            schedule.yield_turn(thread, &NOBODY);
            schedule.stop(thread);
            *turn = thread;
        }
        let first = [order[0], order[1], order[2]];
        assert_eq!(order[3..6], first);
        assert_eq!(order[6..], first);
        let mut sorted = first;
        sorted.sort_unstable();
        assert_eq!(sorted, [0, 1, 2]);
    }

    #[test]
    fn a_server_with_an_urgent_caller_can_yield() {
        // 1 works for 2, and needs something from 0 first.
        let mut schedule = busy(&[1, 1, 3]);
        schedule.leave(2);
        let mut callers = NOBODY;
        callers[1] = Some(2);
        schedule.charge(0, 1000, &callers);
        assert_eq!(schedule.next(&callers), Some(1));
        schedule.run(1);
        schedule.yield_turn(1, &callers);
        schedule.stop(1);
        assert_eq!(schedule.next(&callers), Some(0));
    }
}

/// As in [`crate::ipc`], each proof starts from any valid state.
#[cfg(kani)]
mod proofs {
    use super::*;

    const THREADS: usize = 3;

    /// Any thread may wait for any other, even in a circle.
    #[derive(kani::Arbitrary)]
    struct AnyCallers([Option<usize>; THREADS]);

    impl Callers for AnyCallers {
        fn caller(&self, server: usize) -> Option<usize> {
            self.0[server]
        }
    }

    impl Schedule<THREADS> {
        fn valid(&self) -> bool {
            let mut valid = self.count <= THREADS;
            let (mut present, mut ready) = (0, 0);
            for thread in 0..THREADS {
                let entry = self.entries[thread];
                valid &= entry.urgency.0 <= Urgency::HIGHEST;
                // Nobody is so far ahead that others could keep it waiting forever.
                valid &= entry.time <= self.floor.saturating_add(LEAD);
                if entry.place != Place::Away {
                    present += 1;
                    let mut listed = false;
                    for i in 0..THREADS {
                        listed |= i < self.count && self.present[i] == thread;
                    }
                    valid &= listed;
                    // Nor so far behind that it could keep a CPU for long.
                    valid &= entry.time >= self.floor.saturating_sub(CREDIT);
                }
                ready += usize::from(entry.place == Place::Ready);
            }
            valid && present == self.count && ready == self.ready
        }
    }

    fn any_schedule() -> Schedule<THREADS> {
        let schedule = Schedule {
            entries: core::array::from_fn(|_| Entry {
                time: kani::any(),
                urgency: Urgency(kani::any()),
                place: kani::any(),
            }),
            present: kani::any(),
            count: kani::any(),
            ready: kani::any(),
            floor: kani::any(),
        };
        kani::assume(schedule.valid());
        // More than a hundred years after the start.
        kani::assume(schedule.floor < u64::MAX / 2);
        schedule
    }

    fn any_callers() -> AnyCallers {
        let callers: AnyCallers = kani::any();
        for caller in callers.0.into_iter().flatten() {
            kani::assume(caller < THREADS);
        }
        callers
    }

    fn any_thread() -> usize {
        kani::any_where(|&t: &usize| t < THREADS)
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn a_new_schedule_is_valid() {
        assert!(Schedule::<THREADS>::new().valid());
    }

    /// If any thread waits for a CPU, one of them is next, and none of the others is
    /// before it.
    #[kani::proof]
    #[kani::unwind(4)]
    fn the_next_thread_is_first_in_line() {
        let schedule = any_schedule();
        // Only the order of the times matters here, and small ones can have any order.
        for entry in schedule.entries {
            kani::assume(entry.time < 4);
        }
        let callers = any_callers();
        let next = schedule.next(&callers);
        kani::cover!(next.is_some());
        assert!(next.is_some() == (schedule.ready() > 0));
        if let Some(next) = next {
            assert!(schedule.entries[next].place == Place::Ready);
            let other = any_thread();
            if schedule.entries[other].place == Place::Ready {
                assert!(!schedule.is_before(other, next, &callers));
            }
        }
    }

    /// Coming and going changes no other thread, and leaves a valid state.
    #[kani::proof]
    #[kani::unwind(4)]
    fn threads_come_and_go_alone() {
        let mut schedule = any_schedule();
        let before = schedule.entries;
        let thread = any_thread();
        let place = before[thread].place;
        match kani::any::<u8>() {
            0 if place == Place::Away => schedule.wake(thread),
            1 if place == Place::Away => schedule.start(thread),
            2 if place == Place::Ready => schedule.run(thread),
            3 if place == Place::Running => schedule.stop(thread),
            _ => {
                schedule.leave(thread);
                assert!(schedule.entries[thread].place == Place::Away);
            }
        }
        // Nobody gets a lower time from that.
        assert!(schedule.entries[thread].time >= before[thread].time);
        assert!(schedule.entries[thread].urgency == before[thread].urgency);
        let other = any_thread();
        if other != thread {
            assert!(schedule.entries[other].time == before[other].time);
            assert!(schedule.entries[other].place == before[other].place);
        }
        assert!(schedule.valid());
    }

    /// Whoever yields goes behind one that waits, unless that one is far ahead. Nobody else
    /// is affected but those who wait for the thread.
    #[kani::proof]
    #[kani::unwind(4)]
    fn yielding_lets_others_go_first() {
        let mut schedule = any_schedule();
        let callers = any_callers();
        let (before, thread, other) = (schedule.entries, any_thread(), any_thread());
        kani::assume(schedule.entries[thread].place == Place::Running);
        // It runs, so it doesn't wait for an answer itself.
        kani::assume(!callers.0.contains(&Some(thread)));
        schedule.yield_turn(thread, &callers);
        let time = schedule.entries[thread].time;
        assert!(time >= before[thread].time && time - before[thread].time <= TURN);
        if schedule.entries[other].place == Place::Ready && !callers.0.contains(&Some(other)) {
            let far = before[other].time >= before[thread].time.saturating_add(TURN);
            assert!(time > schedule.entries[other].time || far || time == schedule.floor + LEAD);
        }
        if other != thread && !callers.0.contains(&Some(other)) {
            assert!(schedule.entries[other].time == before[other].time);
        }
        assert!(schedule.valid());
    }

    /// A thread can't get a better place by making others.
    #[kani::proof]
    #[kani::unwind(4)]
    fn a_new_thread_inherits() {
        let mut schedule = any_schedule();
        let (thread, maker) = (any_thread(), any_thread());
        kani::assume(thread != maker && schedule.entries[thread].place == Place::Away);
        schedule.create(thread, maker);
        schedule.start(thread);
        assert!(schedule.urgency(thread) == schedule.urgency(maker));
        assert!(schedule.entries[thread].time >= schedule.entries[maker].time);
        assert!(schedule.entries[thread].time >= schedule.floor);
        assert!(schedule.valid());
    }

    /// Work always costs something, unless the thread is as far ahead as it can be, and
    /// only those who asked for it pay.
    #[kani::proof]
    #[kani::unwind(4)]
    fn work_counts_for_those_who_want_it() {
        let mut schedule = any_schedule();
        let callers = any_callers();
        let (before, floor) = (schedule.entries, schedule.floor);
        let thread = any_thread();
        let cycles: u64 = kani::any_where(|c| *c > 0);
        schedule.charge(thread, cycles, &callers);

        let after = schedule.entries[thread].time;
        assert!(after > before[thread].time || after == floor + LEAD);
        let other = any_thread();
        assert!(schedule.entries[other].time >= before[other].time);
        if other != thread && !callers.0.contains(&Some(other)) {
            assert!(schedule.entries[other].time == before[other].time);
        }
    }

    /// Work leaves a valid state.
    #[kani::proof]
    #[kani::unwind(4)]
    fn work_keeps_everyone_close() {
        let mut schedule = any_schedule();
        let floor = schedule.floor;
        schedule.charge(any_thread(), kani::any(), &any_callers());
        assert!(schedule.floor >= floor);
        assert!(schedule.valid());
    }

    /// Nobody starves: once every other thread worked for long enough, one that waits is
    /// before all of them, however urgent they are.
    #[kani::proof]
    #[kani::unwind(4)]
    fn enough_work_ends_anyones_turn() {
        let mut schedule = any_schedule();
        let nobody = AnyCallers([None; THREADS]);
        let (waiting, running) = (any_thread(), any_thread());
        kani::assume(waiting != running);
        kani::assume(schedule.entries[waiting].place == Place::Ready);
        kani::assume(schedule.entries[running].place == Place::Running);
        // This is the most that one can be behind, at the largest share.
        let enough = (LEAD + CREDIT + 1) << (2 * Urgency::HIGHEST);
        let before = schedule.floor;
        schedule.charge(running, enough, &nobody);
        let ahead = schedule.entries[waiting].time == before + LEAD;
        kani::cover!(!ahead);
        assert!(ahead || schedule.is_before(waiting, running, &nobody));
    }
}
