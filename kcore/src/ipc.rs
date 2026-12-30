//! Who talks to whom: endpoints, replies and notifications.
//!
//! The router only decides. The kernel copies the messages, and blocks and wakes
//! threads. Threads are plain numbers here, below `THREADS`.

use crate::{
    object::{ObjectId, Objects},
    schedule::Callers,
};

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

/// The number of a thread, or [`Link::NONE`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
struct Link(u16);

impl Link {
    const NONE: Self = Self(u16::MAX);

    fn to(thread: usize) -> Self {
        // `Router::new` made sure that all numbers fit.
        Self(thread as u16)
    }

    fn thread(self) -> Option<usize> {
        (self != Self::NONE).then_some(usize::from(self.0))
    }
}

/// The threads that wait at an endpoint or notification, in the order in which they came.
/// Each object has its own, and the threads in it know their neighbours. So nothing here
/// takes longer if there are more threads.
///
/// At an endpoint there are either only callers or only servers, because the first
/// caller doesn't wait if there is a server, and the other way around.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub(crate) struct Queue {
    first: Link,
    last: Link,
}

impl Queue {
    pub(crate) const EMPTY: Self = Self {
        first: Link::NONE,
        last: Link::NONE,
    };
}

/// A thread's neighbours in a queue. They mean nothing while it isn't in one.
#[derive(Clone, Copy)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
struct Neighbours {
    before: Link,
    after: Link,
}

/// Which queue: a server can be in one of each kind at the same time.
#[derive(Clone, Copy)]
enum At {
    Endpoint,
    Notification,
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
    },
    /// Called an endpoint, and `server` has the message.
    AwaitingReply {
        server: usize,
    },
    /// Takes a call, or the bits of the notification if there is one.
    Receiving {
        endpoint: ObjectId,
        notification: Option<ObjectId>,
    },
    Waiting {
        notification: ObjectId,
    },
}

impl State {
    /// The endpoint and the notification in whose queues the thread is.
    fn objects(self) -> [(At, Option<ObjectId>); 2] {
        let (endpoint, notification) = match self {
            Self::Free | Self::AwaitingReply { .. } => (None, None),
            Self::Calling { endpoint, .. } => (Some(endpoint), None),
            Self::Receiving {
                endpoint,
                notification,
            } => (Some(endpoint), notification),
            Self::Waiting { notification } => (None, Some(notification)),
        };
        [(At::Endpoint, endpoint), (At::Notification, notification)]
    }
}

/// Tracks what each of `THREADS` threads is blocked on. The queues are in the [`Objects`],
/// so it must always get the same ones, and [`Self::release`] comes before an endpoint or
/// notification is destroyed.
pub struct Router<const THREADS: usize> {
    states: [State; THREADS],
    /// For each kind of queue.
    neighbours: [[Neighbours; 2]; THREADS],
    /// Per server, the thread it owes a reply.
    callers: [Option<usize>; THREADS],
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
        const { assert!(THREADS <= Link::NONE.0 as usize) };
        let alone = Neighbours {
            before: Link::NONE,
            after: Link::NONE,
        };
        Self {
            states: [State::Free; THREADS],
            neighbours: [[alone; 2]; THREADS],
            callers: [None; THREADS],
        }
    }

    /// `caller` sends a message and waits for the reply.
    pub fn call(&mut self, caller: usize, to: Sender, objects: &mut Objects) -> CallOutcome {
        self.assert_free(caller);
        if let Some(server) = objects.queue(to.endpoint).first.thread()
            && let State::Receiving { .. } = self.states[server]
        {
            self.unblock(server, objects);
            self.connect(caller, server);
            return CallOutcome::Deliver { server };
        }
        let state = State::Calling {
            endpoint: to.endpoint,
            badge: to.badge,
        };
        self.block(caller, state, objects);
        CallOutcome::Block
    }

    /// `server` takes the call that has waited longest, or waits for one.
    pub fn receive(
        &mut self,
        server: usize,
        from: Receiver,
        objects: &mut Objects,
    ) -> Result<ReceiveOutcome, ReplyPending> {
        let state = State::Receiving {
            endpoint: from.endpoint,
            notification: None,
        };
        self.take_call(server, from, state, objects)
    }

    /// Like [`Self::receive`] and [`Self::wait`] at once. Bits come before calls.
    pub fn receive_or_wait(
        &mut self,
        server: usize,
        from: Receiver,
        on: Waiter,
        objects: &mut Objects,
    ) -> Result<EitherOutcome, ReplyPending> {
        self.assert_free(server);
        if self.callers[server].is_some() {
            return Err(ReplyPending);
        }
        let bits = take_bits(on, objects);
        if bits != 0 {
            return Ok(EitherOutcome::Ready { bits });
        }
        let state = State::Receiving {
            endpoint: from.endpoint,
            notification: Some(on.notification),
        };
        Ok(match self.take_call(server, from, state, objects)? {
            ReceiveOutcome::Deliver { caller, badge } => EitherOutcome::Deliver { caller, badge },
            ReceiveOutcome::Block => EitherOutcome::Block,
        })
    }

    /// Gives the server the next call, or blocks it in this state.
    fn take_call(
        &mut self,
        server: usize,
        from: Receiver,
        otherwise: State,
        objects: &mut Objects,
    ) -> Result<ReceiveOutcome, ReplyPending> {
        self.assert_free(server);
        if self.callers[server].is_some() {
            return Err(ReplyPending);
        }
        if let Some(caller) = objects.queue(from.endpoint).first.thread()
            && let State::Calling { badge, .. } = self.states[caller]
        {
            self.unblock(caller, objects);
            self.connect(caller, server);
            return Ok(ReceiveOutcome::Deliver { caller, badge });
        }
        self.block(server, otherwise, objects);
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

    /// Sets the bits of the badge in the notification it is for. If a thread was
    /// waiting, returns it with the bits it must get when it wakes. Does nothing if the
    /// notification is gone.
    pub fn notify(&mut self, to: Notifier, objects: &mut Objects) -> Option<Woken> {
        let pending = objects.bits(to.notification)?;
        *pending |= to.badge;
        let bits = *pending;
        if bits == 0 {
            return None;
        }
        let thread = objects.queue(to.notification).first.thread()?;
        objects.bits(to.notification).map(core::mem::take);
        let received = matches!(self.states[thread], State::Receiving { .. });
        self.unblock(thread, objects);
        Some(Woken {
            thread,
            bits,
            received,
        })
    }

    /// Takes all the bits of a notification, or waits for some.
    pub fn wait(&mut self, thread: usize, on: Waiter, objects: &mut Objects) -> WaitOutcome {
        self.assert_free(thread);
        let bits = take_bits(on, objects);
        if bits != 0 {
            return WaitOutcome::Ready { bits };
        }
        let state = State::Waiting {
            notification: on.notification,
        };
        self.block(thread, state, objects);
        WaitOutcome::Block
    }

    /// Stops a thread from waiting. If a server already took its call, the
    /// server has no caller any more. A caller that the thread itself owes a
    /// reply keeps waiting.
    pub fn cancel(&mut self, thread: usize, objects: &mut Objects) {
        if let State::AwaitingReply { server } = self.states[thread] {
            self.callers[server] = None;
        }
        self.unblock(thread, objects);
    }

    /// Forgets a thread that ended. If it owed a reply, returns the caller,
    /// which must wake up with an error.
    pub fn remove(&mut self, thread: usize, objects: &mut Objects) -> Option<usize> {
        self.cancel(thread, objects);
        self.reply(thread)
    }

    /// Call this until it returns nothing, before an endpoint or notification is
    /// destroyed. It returns the threads that wait there, which must wake up with an
    /// error. A call that a server already took goes on.
    pub fn release(&mut self, object: ObjectId, objects: &mut Objects) -> Option<usize> {
        let thread = objects.queue(object).first.thread()?;
        self.unblock(thread, objects);
        Some(thread)
    }

    fn connect(&mut self, caller: usize, server: usize) {
        self.states[caller] = State::AwaitingReply { server };
        self.callers[server] = Some(caller);
    }

    /// Puts a thread at the end of the queues that the state is about.
    fn block(&mut self, thread: usize, state: State, objects: &mut Objects) {
        self.states[thread] = state;
        for (at, object) in state.objects() {
            let Some(object) = object else { continue };
            let queue = objects.queue(object);
            let before = queue.last;
            queue.last = Link::to(thread);
            match before.thread() {
                None => queue.first = Link::to(thread),
                Some(before) => self.neighbours[before][at as usize].after = Link::to(thread),
            }
            self.neighbours[thread][at as usize] = Neighbours {
                before,
                after: Link::NONE,
            };
        }
    }

    /// Takes a thread out of the queues that it's in, wherever it is in there.
    fn unblock(&mut self, thread: usize, objects: &mut Objects) {
        let state = core::mem::replace(&mut self.states[thread], State::Free);
        for (at, object) in state.objects() {
            let Some(object) = object else { continue };
            let queue = objects.queue(object);
            let Neighbours { before, after } = self.neighbours[thread][at as usize];
            match before.thread() {
                None => queue.first = after,
                Some(before) => self.neighbours[before][at as usize].after = after,
            }
            match after.thread() {
                None => queue.last = before,
                Some(after) => self.neighbours[after][at as usize].before = before,
            }
        }
    }

    fn assert_free(&self, thread: usize) {
        assert!(
            self.states[thread] == State::Free,
            "a blocked thread can't act"
        );
    }
}

/// The bits that are set in a notification, which has none after that.
fn take_bits(on: Waiter, objects: &mut Objects) -> u64 {
    let bits = objects.bits(on.notification);
    core::mem::take(bits.expect("waiting for a notification that is gone"))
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
    use crate::object::{Kind, Record};

    /// A region with an endpoint and a notification.
    fn objects(records: &mut [Record; 3]) -> (Objects<'_>, ObjectId, ObjectId, ObjectId) {
        let mut objects = Objects::new(records);
        let region = objects.add_region(0..3).unwrap();
        let endpoint = objects.retype(region, Kind::Endpoint, 0).unwrap();
        let notification = objects.retype(region, Kind::Notification, 0).unwrap();
        (objects, region, endpoint, notification)
    }

    fn deliver(caller: usize, badge: u64) -> Result<ReceiveOutcome, ReplyPending> {
        Ok(ReceiveOutcome::Deliver { caller, badge })
    }

    const BLOCK: Result<ReceiveOutcome, ReplyPending> = Ok(ReceiveOutcome::Block);

    #[test]
    fn callers_are_served_in_order() {
        let mut records = [Record::RESERVED; 3];
        let (mut objects, _, endpoint, _) = objects(&mut records);
        let mut router = Router::<8>::new();
        for caller in [2, 0, 7, 3, 5, 6] {
            let to = Sender::new(endpoint, 10 + caller as u64);
            assert_eq!(router.call(caller, to, &mut objects), CallOutcome::Block);
        }
        // Whoever gives up doesn't change that for the others, wherever they were.
        for gone in [2, 3, 6] {
            router.cancel(gone, &mut objects);
        }
        router.call(2, Sender::new(endpoint, 12), &mut objects);
        for caller in [0, 7, 5, 2] {
            let next = router.receive(1, Receiver::new(endpoint), &mut objects);
            assert_eq!(next, deliver(caller, 10 + caller as u64));
            assert_eq!(router.reply(1), Some(caller));
        }
        assert_eq!(router.reply(1), None);
        let next = router.receive(1, Receiver::new(endpoint), &mut objects);
        assert_eq!(next, BLOCK);
    }

    #[test]
    fn a_server_answers_before_it_receives_again() {
        let mut records = [Record::RESERVED; 3];
        let (mut objects, _, endpoint, _) = objects(&mut records);
        let (to, from) = (Sender::new(endpoint, 7), Receiver::new(endpoint));
        let mut router = Router::<2>::new();
        assert_eq!(router.receive(1, from, &mut objects), BLOCK);
        let call = router.call(0, to, &mut objects);
        assert_eq!(call, CallOutcome::Deliver { server: 1 });
        assert_eq!(router.receive(1, from, &mut objects), Err(ReplyPending));
    }

    #[test]
    fn a_new_object_in_the_same_frame_gets_no_old_calls() {
        let mut records = [Record::RESERVED; 3];
        let (mut objects, region, old, _) = objects(&mut records);
        let mut router = Router::<2>::new();
        router.call(0, Sender::new(old, 7), &mut objects);
        assert_eq!(router.release(old, &mut objects), Some(0));
        assert_eq!(router.release(old, &mut objects), None);
        objects.reset(region).unwrap();
        let new = objects.retype(region, Kind::Endpoint, 0).unwrap();
        assert_eq!(new.frame(), old.frame());
        let from = Receiver::new(new);
        assert_eq!(router.receive(1, from, &mut objects), BLOCK);
    }

    #[test]
    fn the_dead_release_the_living() {
        let mut records = [Record::RESERVED; 3];
        let (mut objects, _, endpoint, _) = objects(&mut records);
        let (to, from) = (Sender::new(endpoint, 7), Receiver::new(endpoint));
        let mut router = Router::<4>::new();
        router.call(0, to, &mut objects);
        router.call(2, to, &mut objects);
        router.receive(1, from, &mut objects).unwrap();
        assert_eq!(router.remove(1, &mut objects), Some(0));
        assert_eq!(router.release(endpoint, &mut objects), Some(2));
        assert_eq!(router.release(endpoint, &mut objects), None);

        // A dead caller gets no reply.
        router.call(0, to, &mut objects);
        router.receive(1, from, &mut objects).unwrap();
        assert_eq!(router.remove(0, &mut objects), None);
        assert_eq!(router.reply(1), None);
    }

    #[test]
    fn a_late_reply_misses_the_next_call() {
        let mut records = [Record::RESERVED; 3];
        let (mut objects, _, endpoint, _) = objects(&mut records);
        let objects = &mut objects;
        let (to, from) = (Sender::new(endpoint, 7), Receiver::new(endpoint));
        let mut router = Router::<3>::new();
        // Before a server takes the call, there is nothing left of it.
        router.call(0, to, objects);
        router.cancel(0, objects);
        assert_eq!(router.receive(1, from, objects), BLOCK);

        let call = router.call(0, to, objects);
        assert_eq!(call, CallOutcome::Deliver { server: 1 });
        router.cancel(0, objects);
        assert_eq!(router.call(0, to, objects), CallOutcome::Block);
        assert_eq!(router.reply(1), None);
        assert_eq!(router.receive(1, from, objects), deliver(0, 7));
        assert_eq!(router.reply(1), Some(0));
    }

    #[test]
    fn notifications_collect_bits() {
        let mut records = [Record::RESERVED; 3];
        let (mut objects, _, _, notification) = objects(&mut records);
        let objects = &mut objects;
        let mut router = Router::<2>::new();
        let notifier = |badge| Notifier::new(notification, badge);
        let on = Waiter::new(notification);
        assert_eq!(router.notify(notifier(1), objects), None);
        assert_eq!(router.notify(notifier(4), objects), None);
        assert_eq!(router.wait(0, on, objects), WaitOutcome::Ready { bits: 5 });
        assert_eq!(router.wait(0, on, objects), WaitOutcome::Block);
        assert_eq!(router.notify(notifier(0), objects), None);
        let woken = Woken {
            thread: 0,
            bits: 2,
            received: false,
        };
        assert_eq!(router.notify(notifier(2), objects), Some(woken));
        assert_eq!(objects.bits(notification), Some(&mut 0));
    }

    #[test]
    fn a_server_takes_calls_or_bits() {
        let mut records = [Record::RESERVED; 3];
        let (mut objects, _, endpoint, notification) = objects(&mut records);
        let objects = &mut objects;
        let (to, from) = (Sender::new(endpoint, 7), Receiver::new(endpoint));
        let (notifier, on) = (Notifier::new(notification, 4), Waiter::new(notification));
        let mut router = Router::<2>::new();
        let block = Ok(EitherOutcome::Block);
        assert_eq!(router.receive_or_wait(1, from, on, objects), block);
        let woken = Woken {
            thread: 1,
            bits: 4,
            received: true,
        };
        assert_eq!(router.notify(notifier, objects), Some(woken));

        // It doesn't wait for a call any more, so this one waits, after the bits.
        assert_eq!(router.call(0, to, objects), CallOutcome::Block);
        assert_eq!(router.notify(notifier, objects), None);
        let bits = Ok(EitherOutcome::Ready { bits: 4 });
        assert_eq!(router.receive_or_wait(1, from, on, objects), bits);
        let call = Ok(EitherOutcome::Deliver {
            caller: 0,
            badge: 7,
        });
        assert_eq!(router.receive_or_wait(1, from, on, objects), call);
        let pending = Err(ReplyPending);
        assert_eq!(router.receive_or_wait(1, from, on, objects), pending);
        assert_eq!(router.reply(1), Some(0));

        // Without one of the two, there is nothing to wait for.
        assert_eq!(router.receive_or_wait(1, from, on, objects), block);
        assert_eq!(router.release(notification, objects), Some(1));
        assert_eq!(router.release(endpoint, objects), None);
    }
}

/// Each proof starts from any valid state and shows that one operation does the
/// right thing and leaves a valid state. So it holds for any number of
/// operations.
#[cfg(kani)]
mod proofs {
    use super::*;
    use crate::object::{Kind, Record};

    const THREADS: usize = 3;
    /// Two endpoints, then two notifications.
    const OBJECTS: usize = 4;
    const ENDPOINTS: usize = 2;

    /// The threads in each object's queue, in order.
    type Order = [[Option<usize>; THREADS]; OBJECTS];

    /// The bits of each notification.
    fn bits(objects: &mut Objects) -> [u64; OBJECTS] {
        let mut all = [0; OBJECTS];
        for object in ENDPOINTS..OBJECTS {
            let id = objects.id_for_proof(object);
            all[object] = *objects.bits(id).unwrap();
        }
        all
    }

    fn same_bits(expected: [u64; OBJECTS], objects: &mut Objects) -> bool {
        let now = bits(objects);
        let mut same = true;
        // Comparing whole arrays goes byte by byte, which takes Kani forever.
        for object in 0..OBJECTS {
            same &= now[object] == expected[object];
        }
        same
    }

    /// Whether the thread waits at this object.
    fn waits_at(state: State, id: ObjectId) -> bool {
        match state {
            State::Free | State::AwaitingReply { .. } => false,
            State::Calling { endpoint, .. } => endpoint == id,
            State::Receiving {
                endpoint,
                notification,
            } => endpoint == id || notification == Some(id),
            State::Waiting { notification } => notification == id,
        }
    }

    /// Where the thread is in the queue.
    fn place(order: &Order, object: usize, thread: usize) -> Option<usize> {
        let mut found = None;
        for place in 0..THREADS {
            if order[object][place] == Some(thread) {
                found = Some(place);
            }
        }
        found
    }

    /// Nobody gets ahead of anyone else: threads that stay in a queue keep their order,
    /// and new ones are behind them.
    fn assert_fair(before: &Order, after: &Order) {
        let object = kani::any_where(|o: &usize| *o < OBJECTS);
        let (a, b) = (any_thread(), any_thread());
        if let (Some(a_before), Some(a_after), Some(b_after)) = (
            place(before, object, a),
            place(after, object, a),
            place(after, object, b),
        ) {
            match place(before, object, b) {
                Some(b_before) => assert!((a_before < b_before) == (a_after < b_after)),
                None => assert!(a_after < b_after),
            }
        }
    }

    impl Router<THREADS> {
        /// Follows a queue. Returns nothing if it isn't exactly the threads that wait there.
        fn follow(&self, object: usize, objects: &mut Objects) -> Option<[Option<usize>; THREADS]> {
            let id = objects.id_for_proof(object);
            let queue = *objects.queue(id);
            let at = if object < ENDPOINTS {
                At::Endpoint
            } else {
                At::Notification
            } as usize;
            let mut order = [None; THREADS];
            let mut waiting = 0;
            for thread in 0..THREADS {
                waiting += usize::from(waits_at(self.states[thread], id));
            }
            let (mut before, mut next) = (Link::NONE, queue.first);
            for place in 0..THREADS {
                let Some(thread) = next.thread() else { break };
                if thread >= THREADS || !waits_at(self.states[thread], id) {
                    return None;
                }
                let neighbours = self.neighbours[thread][at];
                // This also means that nobody comes twice.
                if neighbours.before != before {
                    return None;
                }
                order[place] = Some(thread);
                waiting = waiting.checked_sub(1)?;
                before = next;
                next = neighbours.after;
            }
            (next == Link::NONE && queue.last == before && waiting == 0).then_some(order)
        }

        /// Returns the queues if the state is valid.
        fn check(&self, objects: &mut Objects) -> Option<Order> {
            let mut order = [[None; THREADS]; OBJECTS];
            for object in 0..OBJECTS {
                order[object] = self.follow(object, objects)?;
            }
            let mut valid = true;
            for thread in 0..THREADS {
                valid &= match self.states[thread] {
                    State::Free => true,
                    State::Waiting { notification } => is_notification(notification, objects),
                    State::Calling { endpoint, .. } => {
                        is_endpoint(endpoint, objects) && !self.anyone_receives(endpoint)
                    }
                    State::AwaitingReply { server } => {
                        server < THREADS && self.callers[server] == Some(thread)
                    }
                    State::Receiving {
                        endpoint,
                        notification,
                    } => {
                        self.callers[thread].is_none()
                            && is_endpoint(endpoint, objects)
                            && match notification {
                                Some(notification) => is_notification(notification, objects),
                                None => true,
                            }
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
            valid.then_some(order)
        }

        fn anyone_receives(&self, on: ObjectId) -> bool {
            let mut found = false;
            for thread in 0..THREADS {
                found |= matches!(
                    self.states[thread],
                    State::Receiving { endpoint, .. } if endpoint == on
                );
            }
            found
        }
    }

    fn is_endpoint(id: ObjectId, objects: &Objects) -> bool {
        id == objects.id_for_proof(0) || id == objects.id_for_proof(1)
    }

    fn is_notification(id: ObjectId, objects: &Objects) -> bool {
        id == objects.id_for_proof(2) || id == objects.id_for_proof(3)
    }

    fn any_records() -> [Record; OBJECTS] {
        [
            Record::any_with_queue(Kind::Endpoint),
            Record::any_with_queue(Kind::Endpoint),
            Record::any_with_queue(Kind::Notification),
            Record::any_with_queue(Kind::Notification),
        ]
    }

    fn any_router(objects: &mut Objects) -> (Router<THREADS>, Order) {
        let router = Router {
            states: kani::any(),
            neighbours: kani::any(),
            callers: kani::any(),
        };
        let order = router.check(objects);
        kani::assume(order.is_some());
        (router, order.unwrap())
    }

    fn any_endpoint(objects: &Objects) -> ObjectId {
        objects.id_for_proof(kani::any_where(|o: &usize| *o < ENDPOINTS))
    }

    fn any_notification(objects: &Objects) -> ObjectId {
        objects.id_for_proof(kani::any_where(|o: &usize| *o >= ENDPOINTS && *o < OBJECTS))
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
    #[kani::unwind(6)]
    fn a_new_router_is_valid() {
        let mut records = [Record::RESERVED; OBJECTS + 1];
        let mut objects = Objects::new(&mut records);
        let region = objects.add_region(0..OBJECTS + 1).unwrap();
        for kind in [Kind::Endpoint, Kind::Notification] {
            let id = objects.retype(region, kind, 0).unwrap();
            assert!(*objects.queue(id) == Queue::EMPTY);
        }
        let mut records = any_records();
        let mut objects = Objects::new_for_proof(&mut records);
        for object in 0..OBJECTS {
            let id = objects.id_for_proof(object);
            *objects.queue(id) = Queue::EMPTY;
        }
        assert!(Router::<THREADS>::new().check(&mut objects).is_some());
    }

    /// A call only reaches a thread that was receiving on that endpoint, and the one that
    /// came first.
    #[kani::proof]
    #[kani::unwind(5)]
    fn call_reaches_only_a_receiver_of_that_endpoint() {
        let mut records = any_records();
        let objects = &mut Objects::new_for_proof(&mut records);
        let (mut router, order) = any_router(objects);
        let (before, bits_before) = (router.states, bits(objects));
        let caller = any_free_thread(&router);
        let to = Sender::new(any_endpoint(objects), kani::any());
        let outcome = router.call(caller, to, objects);
        kani::cover!(outcome != CallOutcome::Block);

        let other = any_thread();
        kani::assume(other != caller);
        match outcome {
            CallOutcome::Deliver { server } => {
                assert!(matches!(
                    before[server],
                    State::Receiving { endpoint, .. } if endpoint == to.endpoint
                ));
                assert!(order[to.endpoint.frame().index()][0] == Some(server));
                assert!(router.states[server] == State::Free);
                assert!(router.states[caller] == State::AwaitingReply { server });
                assert!(other == server || router.states[other] == before[other]);
            }
            CallOutcome::Block => {
                assert!(matches!(
                    router.states[caller],
                    State::Calling { endpoint, badge }
                        if endpoint == to.endpoint && badge == to.badge
                ));
                assert!(router.states[other] == before[other]);
            }
        }
        assert!(same_bits(bits_before, objects));
        assert_fair(&order, &router.check(objects).unwrap());
    }

    /// A server only gets calls made to the endpoint it receives from, with the
    /// caller's own badge, and the one that has waited longest.
    #[kani::proof]
    #[kani::unwind(5)]
    fn receive_takes_only_calls_to_that_endpoint() {
        let mut records = any_records();
        let objects = &mut Objects::new_for_proof(&mut records);
        let (mut router, order) = any_router(objects);
        let (before, bits_before) = (router.states, bits(objects));
        let server = any_free_thread(&router);
        let from = Receiver::new(any_endpoint(objects));
        let outcome = router.receive(server, from, objects);
        kani::cover!(matches!(outcome, Ok(ReceiveOutcome::Deliver { .. })));

        let other = any_thread();
        kani::assume(other != server);
        match outcome {
            Ok(ReceiveOutcome::Deliver { caller, badge }) => {
                assert!(matches!(
                    before[caller],
                    State::Calling { endpoint, badge: b }
                        if endpoint == from.endpoint && b == badge
                ));
                assert!(order[from.endpoint.frame().index()][0] == Some(caller));
                assert!(router.states[caller] == State::AwaitingReply { server });
                assert!(router.states[server] == State::Free);
                assert!(other == caller || router.states[other] == before[other]);
            }
            Ok(ReceiveOutcome::Block) => {
                let state = State::Receiving {
                    endpoint: from.endpoint,
                    notification: None,
                };
                assert!(router.states[server] == state);
                assert!(router.states[other] == before[other]);
            }
            Err(ReplyPending) => {
                assert!(router.states[server] == State::Free);
                assert!(router.states[other] == before[other]);
            }
        }
        assert!(same_bits(bits_before, objects));
        assert_fair(&order, &router.check(objects).unwrap());
    }

    /// The same goes for a server that also takes bits, and those are the ones
    /// that were set.
    #[kani::proof]
    #[kani::unwind(5)]
    fn receive_or_wait_takes_only_what_is_there() {
        let mut records = any_records();
        let objects = &mut Objects::new_for_proof(&mut records);
        let (mut router, order) = any_router(objects);
        let (before, bits_before) = (router.states, bits(objects));
        let server = any_free_thread(&router);
        let from = Receiver::new(any_endpoint(objects));
        let on = Waiter::new(any_notification(objects));
        let notification = on.notification.frame().index();
        let old = bits_before[notification];
        let outcome = router.receive_or_wait(server, from, on, objects);
        kani::cover!(matches!(outcome, Ok(EitherOutcome::Deliver { .. })));
        kani::cover!(matches!(outcome, Ok(EitherOutcome::Ready { .. })));

        let other = any_thread();
        kani::assume(other != server);
        let mut same = router.states[other] == before[other];
        match outcome {
            Ok(EitherOutcome::Deliver { caller, badge }) => {
                assert!(matches!(
                    before[caller],
                    State::Calling { endpoint, badge: b }
                        if endpoint == from.endpoint && b == badge
                ));
                assert!(order[from.endpoint.frame().index()][0] == Some(caller));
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
                let state = State::Receiving {
                    endpoint: from.endpoint,
                    notification: Some(on.notification),
                };
                assert!(router.states[server] == state);
            }
            Err(ReplyPending) => assert!(router.states[server] == State::Free),
        }
        assert!(same);
        let mut expected = bits_before;
        if outcome.is_ok() {
            expected[notification] = 0;
        }
        assert!(same_bits(expected, objects));
        assert_fair(&order, &router.check(objects).unwrap());
    }

    /// A reply only reaches the thread that waits for this server, and works once.
    #[kani::proof]
    #[kani::unwind(5)]
    fn reply_reaches_only_its_caller() {
        let mut records = any_records();
        let objects = &mut Objects::new_for_proof(&mut records);
        let (mut router, order) = any_router(objects);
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
        assert_fair(&order, &router.check(objects).unwrap());
        assert!(router.reply(server).is_none());
    }

    /// Bits go only to a thread that waits for that notification, the first one, and none
    /// are lost or made up.
    #[kani::proof]
    #[kani::unwind(5)]
    fn notify_reaches_only_a_waiter() {
        let mut records = any_records();
        let objects = &mut Objects::new_for_proof(&mut records);
        let (mut router, order) = any_router(objects);
        let (before, bits_before) = (router.states, bits(objects));
        let to = Notifier::new(any_notification(objects), kani::any());
        let notification = to.notification.frame().index();
        let old = bits_before[notification];
        let result = router.notify(to, objects);
        kani::cover!(result.is_some());

        let other = any_thread();
        let mut expected = bits_before;
        match result {
            Some(Woken {
                thread,
                bits,
                received,
            }) => {
                assert!(match before[thread] {
                    State::Waiting { notification } => {
                        notification == to.notification && !received
                    }
                    State::Receiving { notification, .. } => {
                        notification == Some(to.notification) && received
                    }
                    _ => false,
                });
                assert!(order[notification][0] == Some(thread));
                assert!(bits == old | to.badge && bits != 0);
                expected[notification] = 0;
                assert!(router.states[thread] == State::Free);
                assert!(other == thread || router.states[other] == before[other]);
            }
            None => {
                // Nobody waits, or there is nothing to wake up for.
                assert!(old | to.badge == 0 || order[notification][0].is_none());
                expected[notification] = old | to.badge;
                assert!(router.states[other] == before[other]);
            }
        }
        assert!(same_bits(expected, objects));
        assert_fair(&order, &router.check(objects).unwrap());
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn wait_takes_only_bits_that_were_set() {
        let mut records = any_records();
        let objects = &mut Objects::new_for_proof(&mut records);
        let (mut router, order) = any_router(objects);
        let (before, mut expected) = (router.states, bits(objects));
        let thread = any_free_thread(&router);
        let on = Waiter::new(any_notification(objects));
        let old = core::mem::take(&mut expected[on.notification.frame().index()]);
        match router.wait(thread, on, objects) {
            WaitOutcome::Ready { bits } => assert!(bits == old && old != 0),
            WaitOutcome::Block => assert!(old == 0),
        }
        let other = any_thread();
        assert!(other == thread || router.states[other] == before[other]);
        assert!(same_bits(expected, objects));
        assert_fair(&order, &router.check(objects).unwrap());
    }

    /// After a timeout, no message or reply can reach the thread, and nothing
    /// changes for any other blocked thread.
    #[kani::proof]
    #[kani::unwind(5)]
    fn a_cancelled_thread_waits_for_nothing() {
        let mut records = any_records();
        let objects = &mut Objects::new_for_proof(&mut records);
        let (mut router, order) = any_router(objects);
        let (before, callers) = (router.states, router.callers);
        let thread = any_thread();
        router.cancel(thread, objects);
        kani::cover!(matches!(before[thread], State::AwaitingReply { .. }));

        let other = any_thread();
        assert!(router.states[thread] == State::Free);
        assert!(router.callers[other] != Some(thread));
        assert!(other == thread || router.states[other] == before[other]);
        assert!(callers[other] == Some(thread) || router.callers[other] == callers[other]);
        assert_fair(&order, &router.check(objects).unwrap());
    }

    /// When a thread ends, nobody waits for it any more.
    #[kani::proof]
    #[kani::unwind(5)]
    fn an_ended_thread_leaves_nothing_behind() {
        let mut records = any_records();
        let objects = &mut Objects::new_for_proof(&mut records);
        let (mut router, order) = any_router(objects);
        let before = router.states;
        let thread = any_thread();
        let result = router.remove(thread, objects);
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
        assert_fair(&order, &router.check(objects).unwrap());
    }

    /// Before an object is destroyed, exactly the threads that waited on it are released.
    #[kani::proof]
    #[kani::unwind(5)]
    fn release_wakes_everyone_waiting_there() {
        let mut records = any_records();
        let objects = &mut Objects::new_for_proof(&mut records);
        let (mut router, order) = any_router(objects);
        let before = router.states;
        let object = objects.id_for_proof(kani::any_where(|o: &usize| *o < OBJECTS));
        let mut released = [false; THREADS];
        while let Some(thread) = router.release(object, objects) {
            assert!(!released[thread]);
            released[thread] = true;
        }
        let thread = any_thread();
        let waited = waits_at(before[thread], object);
        kani::cover!(waited);
        assert!(released[thread] == waited);
        if waited {
            assert!(router.states[thread] == State::Free);
        } else {
            assert!(router.states[thread] == before[thread]);
        }
        assert_fair(&order, &router.check(objects).unwrap());
        assert!(*objects.queue(object) == Queue::EMPTY);
    }
}
