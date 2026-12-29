//! Who talks to whom: endpoints, replies and notifications.
//!
//! The router only decides. The kernel copies the messages, and blocks and wakes
//! threads. Threads are plain numbers here, below `THREADS`.

use crate::{object::ObjectId, schedule::Callers};

/// The right to call an endpoint. Like the three types below, it only comes out
/// of a capability table, so the kernel can't route IPC without a capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sender {
    endpoint: ObjectId,
    badge: u64,
}

/// The right to receive from an endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receiver {
    endpoint: ObjectId,
}

/// The right to set the bits of `badge` in a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notifier {
    notification: ObjectId,
    badge: u64,
}

/// The right to wait for a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waiter {
    notification: ObjectId,
}

impl Sender {
    pub(crate) const fn new(endpoint: ObjectId, badge: u64) -> Self {
        Self { endpoint, badge }
    }

    pub fn endpoint(self) -> ObjectId {
        self.endpoint
    }

    pub fn badge(self) -> u64 {
        self.badge
    }
}

impl Receiver {
    pub(crate) const fn new(endpoint: ObjectId) -> Self {
        Self { endpoint }
    }

    pub fn endpoint(self) -> ObjectId {
        self.endpoint
    }
}

impl Notifier {
    pub(crate) const fn new(notification: ObjectId, badge: u64) -> Self {
        Self {
            notification,
            badge,
        }
    }

    pub fn notification(self) -> ObjectId {
        self.notification
    }

    pub fn badge(self) -> u64 {
        self.badge
    }
}

impl Waiter {
    pub(crate) const fn new(notification: ObjectId) -> Self {
        Self { notification }
    }

    pub fn notification(self) -> ObjectId {
        self.notification
    }
}

/// What a thread is blocked on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
enum State {
    /// Not blocked on IPC.
    Free,
    /// Called an endpoint, and no server took the call yet.
    Calling {
        endpoint: ObjectId,
        badge: u64,
        ticket: u64,
    },
    /// Called an endpoint, and `server` has the message.
    AwaitingReply {
        server: usize,
    },
    /// Takes a call, or the bits of the notification if there is one.
    Receiving {
        endpoint: ObjectId,
        notification: Option<ObjectId>,
        ticket: u64,
    },
    Waiting {
        notification: ObjectId,
        ticket: u64,
    },
}

impl State {
    /// Whether a blocked thread waits on this endpoint or notification.
    fn waits_on(self, object: ObjectId) -> bool {
        match self {
            Self::Free | Self::AwaitingReply { .. } => false,
            Self::Calling { endpoint, .. } => endpoint == object,
            Self::Receiving {
                endpoint,
                notification,
                ..
            } => endpoint == object || notification == Some(object),
            Self::Waiting { notification, .. } => notification == object,
        }
    }
}

/// Tracks what each of `THREADS` threads is blocked on.
pub struct Router<const THREADS: usize> {
    states: [State; THREADS],
    /// All threads from this one on are free, so nothing needs to look at them.
    end: usize,
    /// Per server, the thread it owes a reply.
    callers: [Option<usize>; THREADS],
    /// Blocked threads take a number, and the lowest is served first.
    next_ticket: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CallOutcome {
    /// `server` was waiting. It now owes the caller a reply, and must get the
    /// message and wake up. The caller blocks.
    Deliver { server: usize },
    /// The caller blocks until a server receives.
    Block,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ReceiveOutcome {
    /// `caller` was waiting. The receiver gets its message and this badge, and
    /// owes it a reply. The receiver carries on, and the caller stays blocked.
    Deliver { caller: usize, badge: u64 },
    /// The receiver blocks until someone calls.
    Block,
}

#[derive(Debug, PartialEq, Eq)]
pub enum WaitOutcome {
    /// These bits were set. The thread carries on.
    Ready {
        bits: u64,
    },
    Block,
}

/// What [`Router::receive_or_wait`] did.
#[derive(Debug, PartialEq, Eq)]
pub enum EitherOutcome {
    /// As in [`ReceiveOutcome`].
    Deliver { caller: usize, badge: u64 },
    /// As in [`WaitOutcome`].
    Ready { bits: u64 },
    /// The thread blocks until there is one of these.
    Block,
}

/// A thread that a notification woke up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Woken {
    pub thread: usize,
    /// What it must get.
    pub bits: u64,
    /// Whether it would also have taken a call.
    pub received: bool,
}

/// The server must answer its current caller first.
#[derive(Debug, PartialEq, Eq)]
pub struct ReplyPending;

impl<const THREADS: usize> Router<THREADS> {
    pub const fn new() -> Self {
        Self {
            states: [State::Free; THREADS],
            end: 0,
            callers: [None; THREADS],
            next_ticket: 0,
        }
    }

    /// `caller` sends a message and waits for the reply.
    pub fn call(&mut self, caller: usize, to: Sender) -> CallOutcome {
        self.assert_free(caller);
        let receiving = |state| match state {
            State::Receiving {
                endpoint, ticket, ..
            } if endpoint == to.endpoint => Some(ticket),
            _ => None,
        };
        if let Some(server) = self.first(receiving) {
            self.states[server] = State::Free;
            self.connect(caller, server);
            return CallOutcome::Deliver { server };
        }
        let ticket = self.take_ticket();
        self.block(
            caller,
            State::Calling {
                endpoint: to.endpoint,
                badge: to.badge,
                ticket,
            },
        );
        CallOutcome::Block
    }

    /// `server` takes the call that has waited longest, or waits for one.
    pub fn receive(
        &mut self,
        server: usize,
        from: Receiver,
    ) -> Result<ReceiveOutcome, ReplyPending> {
        self.assert_free(server);
        if self.callers[server].is_some() {
            return Err(ReplyPending);
        }
        let calling = |state| match state {
            State::Calling {
                endpoint, ticket, ..
            } if endpoint == from.endpoint => Some(ticket),
            _ => None,
        };
        if let Some(caller) = self.first(calling)
            && let State::Calling { badge, .. } = self.states[caller]
        {
            self.connect(caller, server);
            return Ok(ReceiveOutcome::Deliver { caller, badge });
        }
        let ticket = self.take_ticket();
        self.block(
            server,
            State::Receiving {
                endpoint: from.endpoint,
                notification: None,
                ticket,
            },
        );
        Ok(ReceiveOutcome::Block)
    }

    /// Like [`Self::receive`] and [`Self::wait`] at once. Bits come before calls.
    pub fn receive_or_wait(
        &mut self,
        server: usize,
        from: Receiver,
        on: Waiter,
        pending: &mut u64,
    ) -> Result<EitherOutcome, ReplyPending> {
        self.assert_free(server);
        if self.callers[server].is_some() {
            return Err(ReplyPending);
        }
        if *pending != 0 {
            let bits = core::mem::take(pending);
            return Ok(EitherOutcome::Ready { bits });
        }
        Ok(match self.receive(server, from)? {
            ReceiveOutcome::Deliver { caller, badge } => EitherOutcome::Deliver { caller, badge },
            ReceiveOutcome::Block => {
                if let State::Receiving { notification, .. } = &mut self.states[server] {
                    *notification = Some(on.notification);
                }
                EitherOutcome::Block
            }
        })
    }

    /// Ends the call that `server` is handling. Returns the caller, which must
    /// get the reply and wake up, or nothing if there is no such call.
    pub fn reply(&mut self, server: usize) -> Option<usize> {
        self.assert_free(server);
        let caller = self.callers[server].take()?;
        self.states[caller] = State::Free;
        Some(caller)
    }

    /// Adds the badge to the `pending` bits of the notification it is for. If a
    /// thread was waiting, returns it with the bits it must get when it wakes.
    pub fn notify(&mut self, to: Notifier, pending: &mut u64) -> Option<Woken> {
        *pending |= to.badge;
        if *pending == 0 {
            return None;
        }
        let thread = self.first(|state| match state {
            State::Waiting {
                notification,
                ticket,
            } if notification == to.notification => Some(ticket),
            State::Receiving {
                notification,
                ticket,
                ..
            } if notification == Some(to.notification) => Some(ticket),
            _ => None,
        })?;
        let received = matches!(self.states[thread], State::Receiving { .. });
        self.states[thread] = State::Free;
        Some(Woken {
            thread,
            bits: core::mem::take(pending),
            received,
        })
    }

    /// Takes all the `pending` bits of a notification, or waits for some.
    pub fn wait(&mut self, thread: usize, on: Waiter, pending: &mut u64) -> WaitOutcome {
        self.assert_free(thread);
        if *pending != 0 {
            let bits = core::mem::take(pending);
            return WaitOutcome::Ready { bits };
        }
        let ticket = self.take_ticket();
        self.block(
            thread,
            State::Waiting {
                notification: on.notification,
                ticket,
            },
        );
        WaitOutcome::Block
    }

    /// Stops a thread from waiting. If a server already took its call, the
    /// server has no caller any more. A caller that the thread itself owes a
    /// reply keeps waiting.
    pub fn cancel(&mut self, thread: usize) {
        if let State::AwaitingReply { server } = self.states[thread] {
            self.callers[server] = None;
        }
        self.states[thread] = State::Free;
    }

    /// Forgets a thread that ended. If it owed a reply, returns the caller,
    /// which must wake up with an error.
    pub fn remove(&mut self, thread: usize) -> Option<usize> {
        self.cancel(thread);
        let caller = self.reply(thread);
        while self.end > 0 && self.states[self.end - 1] == State::Free {
            self.end -= 1;
        }
        caller
    }

    /// Forgets an endpoint or notification that is about to be destroyed. The
    /// marked threads were waiting on it and must wake up with an error. A call
    /// that a server already took goes on.
    pub fn release(&mut self, object: ObjectId) -> [bool; THREADS] {
        let mut released = [false; THREADS];
        for (state, released) in self.states.iter_mut().zip(&mut released) {
            if state.waits_on(object) {
                *state = State::Free;
                *released = true;
            }
        }
        released
    }

    fn connect(&mut self, caller: usize, server: usize) {
        self.block(caller, State::AwaitingReply { server });
        self.callers[server] = Some(caller);
    }

    fn block(&mut self, thread: usize, state: State) {
        self.states[thread] = state;
        self.end = self.end.max(thread + 1);
    }

    /// The thread with the lowest ticket among those that `ticket` picks.
    fn first(&self, ticket: impl Fn(State) -> Option<u64>) -> Option<usize> {
        let mut first = None;
        for (thread, &state) in self.states[..self.end].iter().enumerate() {
            if let Some(ticket) = ticket(state)
                && first.is_none_or(|(_, lowest)| ticket < lowest)
            {
                first = Some((thread, ticket));
            }
        }
        first.map(|(thread, _)| thread)
    }

    fn take_ticket(&mut self) -> u64 {
        let ticket = self.next_ticket;
        // At a billion a second, this wraps after 584 years. Even then only
        // the order would be off.
        self.next_ticket = ticket.wrapping_add(1);
        ticket
    }

    fn assert_free(&self, thread: usize) {
        assert!(
            self.states[thread] == State::Free,
            "a blocked thread can't act"
        );
    }
}

impl<const THREADS: usize> Callers for Router<THREADS> {
    fn caller(&self, server: usize) -> Option<usize> {
        self.callers[server]
    }
}

impl<const THREADS: usize> Default for Router<THREADS> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENDPOINT: ObjectId = ObjectId::new(1, 0);
    const TO: Sender = Sender::new(ENDPOINT, 7);
    const FROM: Receiver = Receiver::new(ENDPOINT);

    #[test]
    fn callers_are_served_in_order() {
        let mut router = Router::<4>::new();
        for caller in [2, 0, 3] {
            let to = Sender::new(ENDPOINT, 10 + caller as u64);
            assert_eq!(router.call(caller, to), CallOutcome::Block);
        }
        for caller in [2, 0, 3] {
            let badge = 10 + caller as u64;
            assert_eq!(
                router.receive(1, FROM),
                Ok(ReceiveOutcome::Deliver { caller, badge })
            );
            assert_eq!(router.reply(1), Some(caller));
        }
        assert_eq!(router.reply(1), None);
    }

    #[test]
    fn a_server_answers_before_it_receives_again() {
        let mut router = Router::<2>::new();
        assert_eq!(router.receive(1, FROM), Ok(ReceiveOutcome::Block));
        assert_eq!(router.call(0, TO), CallOutcome::Deliver { server: 1 });
        assert_eq!(router.receive(1, FROM), Err(ReplyPending));
    }

    #[test]
    fn a_new_object_in_the_same_frame_gets_no_old_calls() {
        let mut router = Router::<2>::new();
        router.call(0, TO);
        let new = Receiver::new(ObjectId::new(1, 1));
        assert_eq!(router.receive(1, new), Ok(ReceiveOutcome::Block));
    }

    #[test]
    fn the_dead_release_the_living() {
        let mut router = Router::<4>::new();
        router.call(0, TO);
        router.call(2, TO);
        router.receive(1, FROM).unwrap();
        assert_eq!(router.remove(1), Some(0));
        assert_eq!(router.release(ENDPOINT), [false, false, true, false]);

        // A dead caller gets no reply.
        router.call(0, TO);
        router.receive(1, FROM).unwrap();
        assert_eq!(router.remove(0), None);
        assert_eq!(router.reply(1), None);
    }

    #[test]
    fn a_late_reply_misses_the_next_call() {
        let mut router = Router::<3>::new();
        // Before a server takes the call, there is nothing left of it.
        router.call(0, TO);
        router.cancel(0);
        assert_eq!(router.receive(1, FROM), Ok(ReceiveOutcome::Block));

        assert_eq!(router.call(0, TO), CallOutcome::Deliver { server: 1 });
        router.cancel(0);
        assert_eq!(router.call(0, TO), CallOutcome::Block);
        assert_eq!(router.reply(1), None);
        let next = ReceiveOutcome::Deliver {
            caller: 0,
            badge: 7,
        };
        assert_eq!(router.receive(1, FROM), Ok(next));
        assert_eq!(router.reply(1), Some(0));
    }

    #[test]
    fn notifications_collect_bits() {
        let mut router = Router::<2>::new();
        let mut pending = 0;
        let notifier = |badge| Notifier::new(ENDPOINT, badge);
        let on = Waiter::new(ENDPOINT);
        assert_eq!(router.notify(notifier(1), &mut pending), None);
        assert_eq!(router.notify(notifier(4), &mut pending), None);
        assert_eq!(
            router.wait(0, on, &mut pending),
            WaitOutcome::Ready { bits: 5 }
        );
        assert_eq!(router.wait(0, on, &mut pending), WaitOutcome::Block);
        assert_eq!(router.notify(notifier(0), &mut pending), None);
        let woken = Woken {
            thread: 0,
            bits: 2,
            received: false,
        };
        assert_eq!(router.notify(notifier(2), &mut pending), Some(woken));
        assert_eq!(pending, 0);
    }

    #[test]
    fn a_server_takes_calls_or_bits() {
        let notification = ObjectId::new(2, 0);
        let (notifier, on) = (Notifier::new(notification, 4), Waiter::new(notification));
        let mut router = Router::<2>::new();
        let mut pending = 0;
        let receive = |router: &mut Router<2>, pending: &mut u64| {
            router.receive_or_wait(1, FROM, on, pending)
        };
        assert_eq!(receive(&mut router, &mut pending), Ok(EitherOutcome::Block));
        let woken = Woken {
            thread: 1,
            bits: 4,
            received: true,
        };
        assert_eq!(router.notify(notifier, &mut pending), Some(woken));

        // It doesn't wait for a call any more, so this one waits, after the bits.
        assert_eq!(router.call(0, TO), CallOutcome::Block);
        assert_eq!(router.notify(notifier, &mut pending), None);
        let bits = Ok(EitherOutcome::Ready { bits: 4 });
        assert_eq!(receive(&mut router, &mut pending), bits);
        let call = Ok(EitherOutcome::Deliver {
            caller: 0,
            badge: 7,
        });
        assert_eq!(receive(&mut router, &mut pending), call);
        assert_eq!(receive(&mut router, &mut pending), Err(ReplyPending));
        assert_eq!(router.reply(1), Some(0));

        // Without one of the two, there is nothing to wait for.
        assert_eq!(receive(&mut router, &mut pending), Ok(EitherOutcome::Block));
        assert_eq!(router.release(notification), [false, true]);
    }
}

/// Each proof starts from any valid state and shows that one operation does the
/// right thing and leaves a valid state. So it holds for any number of
/// operations.
#[cfg(kani)]
mod proofs {
    use super::*;

    const THREADS: usize = 3;

    impl Router<THREADS> {
        fn valid(&self) -> bool {
            let mut valid = self.end <= THREADS;
            for thread in 0..THREADS {
                valid &= thread < self.end || self.states[thread] == State::Free;
                valid &= match self.states[thread] {
                    State::Free | State::Waiting { .. } => true,
                    State::Calling { endpoint, .. } => !self.anyone_receives(endpoint),
                    State::AwaitingReply { server } => {
                        server < THREADS && self.callers[server] == Some(thread)
                    }
                    State::Receiving { .. } => self.callers[thread].is_none(),
                };
                valid &= match self.callers[thread] {
                    None => true,
                    Some(caller) => {
                        caller < THREADS
                            && self.states[caller] == State::AwaitingReply { server: thread }
                    }
                };
            }
            valid
        }

        fn anyone_receives(&self, on: ObjectId) -> bool {
            let mut found = false;
            for state in self.states {
                found |= matches!(state, State::Receiving { endpoint, .. } if endpoint == on);
            }
            found
        }
    }

    fn any_router() -> Router<THREADS> {
        let router = Router {
            states: kani::any(),
            end: kani::any(),
            callers: kani::any(),
            next_ticket: kani::any(),
        };
        kani::assume(router.valid());
        router
    }

    fn any_thread() -> usize {
        kani::any_where(|&t: &usize| t < THREADS)
    }

    fn any_free_thread(router: &Router<THREADS>) -> usize {
        let thread = any_thread();
        kani::assume(router.states[thread] == State::Free);
        thread
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn a_new_router_is_valid() {
        assert!(Router::<THREADS>::new().valid());
    }

    /// A call only reaches a thread that was receiving on that endpoint.
    #[kani::proof]
    #[kani::unwind(4)]
    fn call_reaches_only_a_receiver_of_that_endpoint() {
        let mut router = any_router();
        let before = router.states;
        let caller = any_free_thread(&router);
        let to = Sender::new(kani::any(), kani::any());
        let outcome = router.call(caller, to);
        kani::cover!(outcome != CallOutcome::Block);

        let other = any_thread();
        kani::assume(other != caller);
        match outcome {
            CallOutcome::Deliver { server } => {
                assert!(matches!(
                    before[server],
                    State::Receiving { endpoint, .. } if endpoint == to.endpoint
                ));
                assert!(router.states[server] == State::Free);
                assert!(router.states[caller] == State::AwaitingReply { server });
                assert!(other == server || router.states[other] == before[other]);
            }
            CallOutcome::Block => {
                assert!(matches!(
                    router.states[caller],
                    State::Calling { endpoint, badge, .. }
                        if endpoint == to.endpoint && badge == to.badge
                ));
                assert!(router.states[other] == before[other]);
            }
        }
        assert!(router.valid());
    }

    /// A server only gets calls made to the endpoint it receives from, with the
    /// caller's own badge.
    #[kani::proof]
    #[kani::unwind(4)]
    fn receive_takes_only_calls_to_that_endpoint() {
        let mut router = any_router();
        let before = router.states;
        let server = any_free_thread(&router);
        let from = Receiver::new(kani::any());
        let outcome = router.receive(server, from);
        kani::cover!(matches!(outcome, Ok(ReceiveOutcome::Deliver { .. })));

        let other = any_thread();
        kani::assume(other != server);
        match outcome {
            Ok(ReceiveOutcome::Deliver { caller, badge }) => {
                assert!(matches!(
                    before[caller],
                    State::Calling { endpoint, badge: b, .. }
                        if endpoint == from.endpoint && b == badge
                ));
                assert!(router.states[caller] == State::AwaitingReply { server });
                assert!(router.states[server] == State::Free);
                assert!(other == caller || router.states[other] == before[other]);
            }
            Ok(ReceiveOutcome::Block) => {
                assert!(matches!(
                    router.states[server],
                    State::Receiving { endpoint, .. } if endpoint == from.endpoint
                ));
                assert!(router.states[other] == before[other]);
            }
            Err(ReplyPending) => {
                assert!(router.states[server] == State::Free);
                assert!(router.states[other] == before[other]);
            }
        }
        assert!(router.valid());
    }

    /// The same goes for a server that also takes bits, and those are the ones
    /// that were set.
    #[kani::proof]
    #[kani::unwind(4)]
    fn receive_or_wait_takes_only_what_is_there() {
        let mut router = any_router();
        let before = router.states;
        let server = any_free_thread(&router);
        let (from, on) = (Receiver::new(kani::any()), Waiter::new(kani::any()));
        let old: u64 = kani::any();
        let mut pending = old;
        let outcome = router.receive_or_wait(server, from, on, &mut pending);
        kani::cover!(matches!(outcome, Ok(EitherOutcome::Deliver { .. })));
        kani::cover!(matches!(outcome, Ok(EitherOutcome::Ready { .. })));

        let other = any_thread();
        kani::assume(other != server);
        let mut same = router.states[other] == before[other];
        match outcome {
            Ok(EitherOutcome::Deliver { caller, badge }) => {
                assert!(matches!(
                    before[caller],
                    State::Calling { endpoint, badge: b, .. }
                        if endpoint == from.endpoint && b == badge
                ));
                assert!(router.states[caller] == State::AwaitingReply { server });
                assert!(router.states[server] == State::Free && old == 0);
                same |= other == caller;
            }
            Ok(EitherOutcome::Ready { bits }) => {
                assert!(bits == old && old != 0);
                assert!(router.states[server] == State::Free);
            }
            Ok(EitherOutcome::Block) => {
                assert!(old == 0);
                assert!(matches!(
                    router.states[server],
                    State::Receiving { endpoint, notification, .. }
                        if endpoint == from.endpoint && notification == Some(on.notification)
                ));
            }
            Err(ReplyPending) => assert!(router.states[server] == State::Free),
        }
        assert!(same);
        assert!(pending == if outcome.is_err() { old } else { 0 });
        assert!(router.valid());
    }

    /// A reply only reaches the thread that waits for this server, and works once.
    #[kani::proof]
    #[kani::unwind(4)]
    fn reply_reaches_only_its_caller() {
        let mut router = any_router();
        let before = router.states;
        let server = any_free_thread(&router);
        let result = router.reply(server);
        kani::cover!(result.is_some());

        let other = any_thread();
        if let Some(caller) = result {
            assert!(before[caller] == State::AwaitingReply { server });
            assert!(router.states[caller] == State::Free);
        }
        assert!(result == Some(other) || router.states[other] == before[other]);
        assert!(router.valid());
        assert!(router.reply(server).is_none());
    }

    /// Bits go only to a thread that waits for that notification, and none are
    /// lost or made up.
    #[kani::proof]
    #[kani::unwind(4)]
    fn notify_reaches_only_a_waiter() {
        let mut router = any_router();
        let before = router.states;
        let old: u64 = kani::any();
        let mut pending = old;
        let to = Notifier::new(kani::any(), kani::any());
        let result = router.notify(to, &mut pending);
        kani::cover!(result.is_some());

        let other = any_thread();
        match result {
            Some(Woken {
                thread,
                bits,
                received,
            }) => {
                assert!(match before[thread] {
                    State::Waiting { notification, .. } => {
                        notification == to.notification && !received
                    }
                    State::Receiving { notification, .. } => {
                        notification == Some(to.notification) && received
                    }
                    _ => false,
                });
                assert!(bits == old | to.badge && bits != 0 && pending == 0);
                assert!(router.states[thread] == State::Free);
                assert!(other == thread || router.states[other] == before[other]);
            }
            None => {
                assert!(pending == old | to.badge);
                assert!(router.states[other] == before[other]);
            }
        }
        assert!(router.valid());
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn wait_takes_only_bits_that_were_set() {
        let mut router = any_router();
        let old: u64 = kani::any();
        let mut pending = old;
        let thread = any_free_thread(&router);
        match router.wait(thread, Waiter::new(kani::any()), &mut pending) {
            WaitOutcome::Ready { bits } => assert!(bits == old),
            WaitOutcome::Block => assert!(old == 0),
        }
        assert!(pending == 0 && router.valid());
    }

    /// After a timeout, no message or reply can reach the thread, and nothing
    /// changes for any other blocked thread.
    #[kani::proof]
    #[kani::unwind(4)]
    fn a_cancelled_thread_waits_for_nothing() {
        let mut router = any_router();
        let (before, callers) = (router.states, router.callers);
        let thread = any_thread();
        router.cancel(thread);
        kani::cover!(matches!(before[thread], State::AwaitingReply { .. }));

        let other = any_thread();
        assert!(router.states[thread] == State::Free);
        assert!(router.callers[other] != Some(thread));
        assert!(other == thread || router.states[other] == before[other]);
        assert!(callers[other] == Some(thread) || router.callers[other] == callers[other]);
        assert!(router.valid());
    }

    /// When a thread ends, nobody waits for it any more.
    #[kani::proof]
    #[kani::unwind(4)]
    fn an_ended_thread_leaves_nothing_behind() {
        let mut router = any_router();
        let before = router.states;
        let thread = any_thread();
        let result = router.remove(thread);
        kani::cover!(result.is_some());

        let other = any_thread();
        assert!(router.states[thread] == State::Free);
        assert!(router.callers[thread].is_none());
        assert!(router.states[other] != State::AwaitingReply { server: thread });
        if let Some(caller) = result {
            assert!(before[caller] == State::AwaitingReply { server: thread });
        }
        let changed = other == thread || result == Some(other);
        assert!(changed || router.states[other] == before[other]);
        assert!(router.valid());
    }

    /// Destroying an object releases exactly the threads that waited on it.
    #[kani::proof]
    #[kani::unwind(4)]
    fn release_wakes_everyone_waiting_there() {
        let mut router = any_router();
        let before = router.states;
        let object: ObjectId = kani::any();
        let released = router.release(object);
        let thread = any_thread();
        let waited = match before[thread] {
            State::Calling { endpoint, .. } => endpoint == object,
            State::Receiving {
                endpoint,
                notification,
                ..
            } => endpoint == object || notification == Some(object),
            State::Waiting { notification, .. } => notification == object,
            State::Free | State::AwaitingReply { .. } => false,
        };
        kani::cover!(waited);
        assert!(released[thread] == waited);
        if waited {
            assert!(router.states[thread] == State::Free);
        } else {
            assert!(router.states[thread] == before[thread]);
        }
        assert!(router.valid());
    }
}
