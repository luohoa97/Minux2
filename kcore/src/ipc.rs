//! Who talks to whom: endpoints, replies and notifications.
//!
//! The router only decides. The kernel copies the messages, and blocks and wakes
//! threads. Threads are plain numbers here, below `THREADS`.

/// An endpoint. Only [`Router::create_endpoint`] makes new ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct EndpointId(usize);

/// A notification. Only [`Router::create_notification`] makes new ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct NotificationId(usize);

/// The right to call an endpoint. Like the three types below, it only comes out
/// of a capability table, so the kernel can't route IPC without a capability.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sender {
    endpoint: EndpointId,
    badge: u64,
}

/// The right to receive from an endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receiver {
    endpoint: EndpointId,
}

/// The right to set the bits of `badge` in a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Notifier {
    notification: NotificationId,
    badge: u64,
}

/// The right to wait for a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Waiter {
    notification: NotificationId,
}

impl Sender {
    pub(crate) fn new(endpoint: EndpointId, badge: u64) -> Self {
        Self { endpoint, badge }
    }

    pub fn endpoint(self) -> EndpointId {
        self.endpoint
    }

    pub fn badge(self) -> u64 {
        self.badge
    }
}

impl Receiver {
    pub(crate) fn new(endpoint: EndpointId) -> Self {
        Self { endpoint }
    }

    pub fn endpoint(self) -> EndpointId {
        self.endpoint
    }
}

impl Notifier {
    pub(crate) fn new(notification: NotificationId, badge: u64) -> Self {
        Self {
            notification,
            badge,
        }
    }

    pub fn notification(self) -> NotificationId {
        self.notification
    }

    pub fn badge(self) -> u64 {
        self.badge
    }
}

impl Waiter {
    pub(crate) fn new(notification: NotificationId) -> Self {
        Self { notification }
    }

    pub fn notification(self) -> NotificationId {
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
        endpoint: EndpointId,
        badge: u64,
        ticket: u64,
    },
    /// Called an endpoint, and `server` has the message.
    AwaitingReply {
        server: usize,
    },
    Receiving {
        endpoint: EndpointId,
        ticket: u64,
    },
    Waiting {
        notification: NotificationId,
        ticket: u64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
enum Endpoint {
    Unused,
    Open,
    /// Nobody is left who could receive from it.
    Closed,
}

/// `THREADS` threads, and `OBJECTS` each of endpoints and notifications.
pub struct Router<const THREADS: usize, const OBJECTS: usize> {
    states: [State; THREADS],
    /// Per server, the thread it owes a reply.
    callers: [Option<usize>; THREADS],
    endpoints: [Endpoint; OBJECTS],
    /// The bits set in each notification that is in use.
    notifications: [Option<u64>; OBJECTS],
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

/// The endpoint is closed.
#[derive(Debug, PartialEq, Eq)]
pub struct Disconnected;

#[derive(Debug, PartialEq, Eq)]
pub enum ReceiveError {
    Disconnected,
    /// The server must answer its current caller first.
    ReplyPending,
}

impl<const THREADS: usize, const OBJECTS: usize> Router<THREADS, OBJECTS> {
    pub const fn new() -> Self {
        Self {
            states: [State::Free; THREADS],
            callers: [None; THREADS],
            endpoints: [Endpoint::Unused; OBJECTS],
            notifications: [None; OBJECTS],
            next_ticket: 0,
        }
    }

    pub fn create_endpoint(&mut self) -> Option<EndpointId> {
        let unused = |e: &Endpoint| *e == Endpoint::Unused;
        let index = self.endpoints.iter().position(unused)?;
        self.endpoints[index] = Endpoint::Open;
        Some(EndpointId(index))
    }

    pub fn create_notification(&mut self) -> Option<NotificationId> {
        let index = self.notifications.iter().position(Option::is_none)?;
        self.notifications[index] = Some(0);
        Some(NotificationId(index))
    }

    /// `caller` sends a message and waits for the reply.
    pub fn call(&mut self, caller: usize, to: Sender) -> Result<CallOutcome, Disconnected> {
        self.assert_free(caller);
        if self.endpoints[to.endpoint.0] != Endpoint::Open {
            return Err(Disconnected);
        }
        let receiving = |state| match state {
            State::Receiving { endpoint, ticket } if endpoint == to.endpoint => Some(ticket),
            _ => None,
        };
        if let Some(server) = self.first(receiving) {
            self.states[server] = State::Free;
            self.connect(caller, server);
            return Ok(CallOutcome::Deliver { server });
        }
        self.states[caller] = State::Calling {
            endpoint: to.endpoint,
            badge: to.badge,
            ticket: self.take_ticket(),
        };
        Ok(CallOutcome::Block)
    }

    /// `server` takes the call that has waited longest, or waits for one.
    pub fn receive(
        &mut self,
        server: usize,
        from: Receiver,
    ) -> Result<ReceiveOutcome, ReceiveError> {
        self.assert_free(server);
        if self.callers[server].is_some() {
            return Err(ReceiveError::ReplyPending);
        }
        if self.endpoints[from.endpoint.0] != Endpoint::Open {
            return Err(ReceiveError::Disconnected);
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
        self.states[server] = State::Receiving {
            endpoint: from.endpoint,
            ticket: self.take_ticket(),
        };
        Ok(ReceiveOutcome::Block)
    }

    /// Ends the call that `server` is handling. Returns the caller, which must
    /// get the reply and wake up, or nothing if there is no such call.
    pub fn reply(&mut self, server: usize) -> Option<usize> {
        self.assert_free(server);
        let caller = self.callers[server].take()?;
        self.states[caller] = State::Free;
        Some(caller)
    }

    /// Sets bits in a notification. If a thread was waiting, returns it with
    /// the bits it must get when it wakes up.
    pub fn notify(&mut self, to: Notifier) -> Option<(usize, u64)> {
        let index = to.notification.0;
        let bits = self.notifications[index].unwrap_or(0) | to.badge;
        let waiting = |state| match state {
            State::Waiting {
                notification,
                ticket,
            } if notification == to.notification => Some(ticket),
            _ => None,
        };
        if bits != 0
            && let Some(thread) = self.first(waiting)
        {
            self.states[thread] = State::Free;
            self.notifications[index] = Some(0);
            return Some((thread, bits));
        }
        self.notifications[index] = Some(bits);
        None
    }

    /// Takes all the bits set in a notification, or waits for some.
    pub fn wait(&mut self, thread: usize, on: Waiter) -> WaitOutcome {
        self.assert_free(thread);
        let index = on.notification.0;
        match self.notifications[index] {
            Some(bits) if bits != 0 => {
                self.notifications[index] = Some(0);
                WaitOutcome::Ready { bits }
            }
            _ => {
                self.states[thread] = State::Waiting {
                    notification: on.notification,
                    ticket: self.take_ticket(),
                };
                WaitOutcome::Block
            }
        }
    }

    /// Forgets a thread that ended. If it owed a reply, returns the caller,
    /// which must wake up with an error.
    pub fn remove(&mut self, thread: usize) -> Option<usize> {
        if let State::AwaitingReply { server } = self.states[thread] {
            self.callers[server] = None;
        }
        self.states[thread] = State::Free;
        self.reply(thread)
    }

    /// Closes an endpoint for good, because nobody is left to receive from it.
    /// The marked threads were waiting there and must wake up with an error.
    pub fn close(&mut self, endpoint: EndpointId) -> [bool; THREADS] {
        self.endpoints[endpoint.0] = Endpoint::Closed;
        let mut released = [false; THREADS];
        for (state, released) in self.states.iter_mut().zip(&mut released) {
            if let State::Calling { endpoint: e, .. } | State::Receiving { endpoint: e, .. } =
                *state
                && e == endpoint
            {
                *state = State::Free;
                *released = true;
            }
        }
        released
    }

    fn connect(&mut self, caller: usize, server: usize) {
        self.states[caller] = State::AwaitingReply { server };
        self.callers[server] = Some(caller);
    }

    /// The thread with the lowest ticket among those that `ticket` picks.
    fn first(&self, ticket: impl Fn(State) -> Option<u64>) -> Option<usize> {
        let mut first = None;
        for (thread, &state) in self.states.iter().enumerate() {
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

impl<const THREADS: usize, const OBJECTS: usize> Default for Router<THREADS, OBJECTS> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn router() -> (Router<4, 2>, EndpointId) {
        let mut router = Router::new();
        let endpoint = router.create_endpoint().unwrap();
        (router, endpoint)
    }

    #[test]
    fn callers_are_served_in_order() {
        let (mut router, endpoint) = router();
        for caller in [2, 0, 3] {
            let to = Sender::new(endpoint, 10 + caller as u64);
            assert_eq!(router.call(caller, to), Ok(CallOutcome::Block));
        }
        for caller in [2, 0, 3] {
            let badge = 10 + caller as u64;
            assert_eq!(
                router.receive(1, Receiver::new(endpoint)),
                Ok(ReceiveOutcome::Deliver { caller, badge })
            );
            assert_eq!(router.reply(1), Some(caller));
        }
        assert_eq!(router.reply(1), None);
    }

    #[test]
    fn a_server_answers_before_it_receives_again() {
        let (mut router, endpoint) = router();
        let from = Receiver::new(endpoint);
        assert_eq!(router.receive(1, from), Ok(ReceiveOutcome::Block));
        assert_eq!(
            router.call(0, Sender::new(endpoint, 0)),
            Ok(CallOutcome::Deliver { server: 1 })
        );
        assert_eq!(router.receive(1, from), Err(ReceiveError::ReplyPending));
    }

    #[test]
    fn a_dead_server_releases_its_callers() {
        let (mut router, endpoint) = router();
        let to = Sender::new(endpoint, 0);
        router.call(0, to).unwrap();
        router.call(2, to).unwrap();
        router.receive(1, Receiver::new(endpoint)).unwrap();
        assert_eq!(router.remove(1), Some(0));
        assert_eq!(router.close(endpoint), [false, false, true, false]);
        assert_eq!(router.call(0, to), Err(Disconnected));
    }

    #[test]
    fn a_dead_caller_gets_no_reply() {
        let (mut router, endpoint) = router();
        router.call(0, Sender::new(endpoint, 0)).unwrap();
        router.receive(1, Receiver::new(endpoint)).unwrap();
        assert_eq!(router.remove(0), None);
        assert_eq!(router.reply(1), None);
    }

    #[test]
    fn notifications_collect_bits() {
        let mut router = Router::<2, 1>::new();
        let id = router.create_notification().unwrap();
        assert_eq!(router.create_notification(), None);
        assert_eq!(router.notify(Notifier::new(id, 1)), None);
        assert_eq!(router.notify(Notifier::new(id, 4)), None);
        let on = Waiter::new(id);
        assert_eq!(router.wait(0, on), WaitOutcome::Ready { bits: 5 });
        assert_eq!(router.wait(0, on), WaitOutcome::Block);
        assert_eq!(router.notify(Notifier::new(id, 0)), None);
        assert_eq!(router.notify(Notifier::new(id, 2)), Some((0, 2)));
    }
}

/// Each proof starts from any valid state and shows that one operation does the
/// right thing and leaves a valid state. So it holds for any number of
/// operations.
#[cfg(kani)]
mod proofs {
    use super::*;

    const THREADS: usize = 3;
    const OBJECTS: usize = 2;
    type SmallRouter = Router<THREADS, OBJECTS>;

    impl SmallRouter {
        fn valid(&self) -> bool {
            let mut valid = true;
            for thread in 0..THREADS {
                valid &= match self.states[thread] {
                    State::Free => true,
                    State::Calling { endpoint, .. } => {
                        endpoint.0 < OBJECTS
                            && self.endpoints[endpoint.0] == Endpoint::Open
                            && !self.anyone_receives(endpoint)
                    }
                    State::AwaitingReply { server } => {
                        server < THREADS && self.callers[server] == Some(thread)
                    }
                    State::Receiving { endpoint, .. } => {
                        endpoint.0 < OBJECTS
                            && self.endpoints[endpoint.0] == Endpoint::Open
                            && self.callers[thread].is_none()
                    }
                    State::Waiting { notification, .. } => {
                        notification.0 < OBJECTS && self.notifications[notification.0] == Some(0)
                    }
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

        fn anyone_receives(&self, on: EndpointId) -> bool {
            let mut found = false;
            for state in self.states {
                found |= matches!(state, State::Receiving { endpoint, .. } if endpoint == on);
            }
            found
        }
    }

    fn any_router() -> SmallRouter {
        let router = SmallRouter {
            states: kani::any(),
            callers: kani::any(),
            endpoints: kani::any(),
            notifications: kani::any(),
            next_ticket: kani::any(),
        };
        kani::assume(router.valid());
        router
    }

    fn any_endpoint() -> EndpointId {
        EndpointId(kani::any_where(|&i: &usize| i < OBJECTS))
    }

    fn any_notification(router: &SmallRouter) -> NotificationId {
        let index = kani::any_where(|&i: &usize| i < OBJECTS);
        kani::assume(router.notifications[index].is_some());
        NotificationId(index)
    }

    fn any_thread() -> usize {
        kani::any_where(|&t: &usize| t < THREADS)
    }

    fn any_free_thread(router: &SmallRouter) -> usize {
        let thread = any_thread();
        kani::assume(router.states[thread] == State::Free);
        thread
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn a_new_router_is_valid() {
        let mut router = SmallRouter::new();
        assert!(router.valid());
        let id = router.create_endpoint().unwrap();
        assert!(router.valid() && router.endpoints[id.0] == Endpoint::Open);
    }

    /// Creating an object never touches one that is in use.
    #[kani::proof]
    #[kani::unwind(4)]
    fn new_objects_were_unused() {
        let mut router = any_router();
        let (endpoints, notifications) = (router.endpoints, router.notifications);
        if let Some(id) = router.create_endpoint() {
            assert!(endpoints[id.0] == Endpoint::Unused);
        }
        if let Some(id) = router.create_notification() {
            assert!(notifications[id.0].is_none());
        }
        assert!(router.valid());
    }

    /// A call only reaches a thread that was receiving on that endpoint.
    #[kani::proof]
    #[kani::unwind(4)]
    fn call_reaches_only_a_receiver_of_that_endpoint() {
        let mut router = any_router();
        let before = router.states;
        let caller = any_free_thread(&router);
        let to = Sender::new(any_endpoint(), kani::any());
        let outcome = router.call(caller, to);
        kani::cover!(matches!(outcome, Ok(CallOutcome::Deliver { .. })));

        let other = any_thread();
        kani::assume(other != caller);
        match outcome {
            Ok(CallOutcome::Deliver { server }) => {
                assert!(matches!(
                    before[server],
                    State::Receiving { endpoint, .. } if endpoint == to.endpoint
                ));
                assert!(router.states[server] == State::Free);
                assert!(router.states[caller] == State::AwaitingReply { server });
                assert!(other == server || router.states[other] == before[other]);
            }
            Ok(CallOutcome::Block) => {
                assert!(matches!(
                    router.states[caller],
                    State::Calling { endpoint, badge, .. }
                        if endpoint == to.endpoint && badge == to.badge
                ));
                assert!(router.states[other] == before[other]);
            }
            Err(Disconnected) => {
                assert!(router.states[caller] == State::Free);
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
        let from = Receiver::new(any_endpoint());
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
            Err(_) => {
                assert!(router.states[server] == State::Free);
                assert!(router.states[other] == before[other]);
            }
        }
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
        let id = any_notification(&router);
        let pending = router.notifications[id.0].unwrap();
        let to = Notifier::new(id, kani::any());
        let result = router.notify(to);
        kani::cover!(result.is_some());

        let other = any_thread();
        match result {
            Some((thread, bits)) => {
                assert!(matches!(
                    before[thread],
                    State::Waiting { notification, .. } if notification == id
                ));
                assert!(bits == pending | to.badge && bits != 0);
                assert!(router.states[thread] == State::Free);
                assert!(other == thread || router.states[other] == before[other]);
            }
            None => {
                assert!(router.notifications[id.0] == Some(pending | to.badge));
                assert!(router.states[other] == before[other]);
            }
        }
        assert!(router.valid());
    }

    #[kani::proof]
    #[kani::unwind(4)]
    fn wait_takes_only_bits_that_were_set() {
        let mut router = any_router();
        let id = any_notification(&router);
        let pending = router.notifications[id.0].unwrap();
        let thread = any_free_thread(&router);
        match router.wait(thread, Waiter::new(id)) {
            WaitOutcome::Ready { bits } => {
                assert!(bits == pending && router.notifications[id.0] == Some(0));
            }
            WaitOutcome::Block => assert!(pending == 0),
        }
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

    /// Closing an endpoint releases exactly the threads that were waiting there.
    #[kani::proof]
    #[kani::unwind(4)]
    fn close_releases_everyone_waiting_there() {
        let mut router = any_router();
        let before = router.states;
        let id = any_endpoint();
        let released = router.close(id);
        let thread = any_thread();
        let waited = matches!(
            before[thread],
            State::Calling { endpoint, .. } | State::Receiving { endpoint, .. }
                if endpoint == id
        );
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
