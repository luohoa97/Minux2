//! IPC between programs. The tests with calls run once on the normal path and
//! once on the fast path. Lines that start with "result:" must be the same.

use crate::{Grant, IPC, Tests, check, let_others_run, log, ok};
use abi::{Error, kind, rights};
use core::num::NonZeroU32;
use rt::{
    Endpoint, Event, Extra, Message, Notification, clock,
    object::{Status, copy, make, make_region, reset, status},
    reply, sleep,
};

/// Roles of the `ipc` program.
pub const SERVE: u64 = 0;
pub const CLIENT: u64 = 1;
const STOP_SERVER: u64 = 2;
const RECEIVE_AND_EXIT: u64 = 3;
const RECEIVE_AND_CRASH: u64 = 4;
const EXPECT_DISCONNECT: u64 = 5;
const MISUSE: u64 = 6;
const WAIT: u64 = 7;
const NOTIFY_TWICE: u64 = 8;
const FORWARD: u64 = 9;
const CALL_ONCE: u64 = 10;
const REPLY_LATE: u64 = 11;
const BORROW: u64 = 12;
const REPLY_TOO_LATE: u64 = 13;
const SLEEP_AND_NOTIFY: u64 = 14;

pub fn send(endpoint: u64, badge: u64) -> Grant {
    (endpoint, rights::SEND, badge)
}

pub fn receive(endpoint: u64) -> Grant {
    (endpoint, rights::RECV, 0)
}

/// Two servers with two clients each. Every client checks its replies, and that
/// they carry its badge. A mixed-up message would change a server's exit code.
pub fn replies(t: &mut Tests) {
    let endpoints = [(); 2].map(|()| ok(make(t.memory, kind::ENDPOINT)));
    // One client starts before its server, and one after.
    let early = [0, 1].map(|i| t.start(IPC, CLIENT, &[send(endpoints[i], 10 + i as u64)]));
    let servers = endpoints.map(|endpoint| t.start(IPC, SERVE, &[receive(endpoint)]));
    let late = [0, 1].map(|i| t.start(IPC, CLIENT, &[send(endpoints[i], 20 + i as u64)]));
    for i in [0, 1] {
        let badge = i as u64;
        check(t.wait(early[i]), Status::Exited(10 + badge));
        check(t.wait(late[i]), Status::Exited(20 + badge));
        let stop = t.run(IPC, STOP_SERVER, &[send(endpoints[i], 0)]);
        check(stop, Status::Exited(0));
    }
    let sums = servers.map(|server| t.wait(server));
    log!("result: {sums:?}");
    check(sums[0] != sums[1], true); // they got different badges
    for endpoint in endpoints {
        ok(rt::object::delete(endpoint));
    }
}

pub fn death(t: &mut Tests) {
    let region = ok(make_region(t.memory, 8));
    for role in [RECEIVE_AND_EXIT, RECEIVE_AND_CRASH] {
        let endpoint = ok(make(region, kind::ENDPOINT));
        let clients = [1, 2, 3].map(|b| t.start(IPC, EXPECT_DISCONNECT, &[send(endpoint, b)]));
        let status_of_server = t.run(IPC, role, &[receive(endpoint)]);
        let killed = matches!(status_of_server, Status::Killed { .. });
        check(killed, role == RECEIVE_AND_CRASH);
        // It took one call. The others wait for the next server.
        let_others_run();
        let running = clients.map(|c| ok(status(c.child.thread)) == Status::Running);
        let waiting = running.iter().filter(|r| **r).count();
        log!("result: {waiting} still wait");
        check(waiting, 2);
        // Now there will never be one.
        ok(reset(region));
        for client in clients {
            check(t.wait(client), Status::Exited(0));
        }
        let error = Endpoint(endpoint).call(Message::default());
        check(error, Err(Error::BadHandle));
        ok(rt::object::delete(endpoint));
    }

    // With a second server, only the caller of the dead one notices.
    let endpoint = ok(make(region, kind::ENDPOINT));
    let crasher = t.start(IPC, RECEIVE_AND_CRASH, &[receive(endpoint)]);
    // Whoever receives first gets the first call.
    let_others_run();
    let survivor = t.start(IPC, SERVE, &[receive(endpoint)]);
    let_others_run();
    let victim = t.start(IPC, CALL_ONCE, &[send(endpoint, 5)]);
    check(t.wait(victim), Status::Exited(1));
    check(matches!(t.wait(crasher), Status::Killed { .. }), true);
    let grants = [send(endpoint, 9)];
    check(t.run(IPC, CLIENT, &grants), Status::Exited(9));
    check(t.run(IPC, STOP_SERVER, &grants), Status::Exited(0));
    log!("result: {:?}", t.wait(survivor));

    // A client that is destroyed gets no reply, and the server carries on.
    let [front, back] = [(); 2].map(|()| ok(make(t.memory, kind::ENDPOINT)));
    let server = t.start(IPC, FORWARD, &[receive(front), send(back, 3)]);
    let client = t.start(IPC, CALL_ONCE, &[send(front, 5)]);
    let request = ok(Endpoint(back).recv());
    check(request.badge, 3);
    t.destroy(client);
    ok(rt::reply(Message::default()));
    // It exits with 1 because it had no caller to reply to.
    check(t.wait(server), Status::Exited(1));
}

pub fn rules(t: &mut Tests) {
    let [a, b] = [(); 2].map(|()| ok(make(t.memory, kind::ENDPOINT)));
    let notification = ok(make(t.memory, kind::NOTIFICATION));
    let grants = [send(a, 0), receive(b), (notification, 0, 0)];
    check(t.run(IPC, MISUSE, &grants), Status::Exited(0));

    // A server that calls another server, which breaks the reply rules. The
    // client gets the badge of the server in the middle.
    let [front, back] = [a, b];
    let running = [
        t.start(IPC, FORWARD, &[receive(front), send(back, 77)]),
        t.start(IPC, REPLY_LATE, &[receive(back)]),
        t.start(IPC, CALL_ONCE, &[send(front, 5)]),
    ];
    let statuses = running.map(|r| t.wait(r));
    check(statuses, [0, 0, 77].map(Status::Exited));
    log!("result: {statuses:?}");
}

pub fn notify(t: &mut Tests) {
    // Bits set before anyone waits are kept, and they add up.
    let early = ok(make(t.memory, kind::NOTIFICATION));
    for bit in [1, 4] {
        let status = t.run(IPC, NOTIFY_TWICE, &[send(early, bit)]);
        check(status, Status::Exited(0));
    }
    check(t.run(IPC, WAIT, &[receive(early)]), Status::Exited(5));

    // A thread that waits first is woken up.
    let late = ok(make(t.memory, kind::NOTIFICATION));
    let waiter = t.start(IPC, WAIT, &[receive(late)]);
    let_others_run();
    check(ok(status(waiter.child.thread)), Status::Running);
    let sender = t.run(IPC, NOTIFY_TWICE, &[send(late, 8)]);
    check(sender, Status::Exited(0));
    let got = t.wait(waiter);
    check(got, Status::Exited(8));
}

/// Capabilities travel in messages, with no more rights than the sender allows.
pub fn send_capabilities(t: &mut Tests) {
    const RECEIVED: u64 = 1;
    const NOTIFIED: u64 = 2;

    let endpoint = ok(make(t.memory, kind::ENDPOINT));
    let notification = ok(make(t.memory, kind::NOTIFICATION));
    let badged = ok(copy(notification, rights::ALL, 6));
    let borrower = t.start(IPC, BORROW, &[receive(endpoint)]);
    let call = |handle, keep| {
        let extra = Extra {
            send: Some((handle, keep)),
            accept: true,
        };
        Endpoint(endpoint).call_with(Message::default(), extra)
    };

    // It may notify, but not pass the capability on.
    let reply = ok(call(badged, rights::SEND));
    check(reply.message.label, RECEIVED | NOTIFIED);
    check(reply.capability, None);
    check(Notification(notification).wait(), Ok(6));

    // Now it may, and what comes back can still only do that. It keeps the badge.
    let reply = ok(call(badged, rights::SEND | rights::GRANT));
    check(reply.message.label, RECEIVED | NOTIFIED);
    let back = ok(reply.capability.ok_or("nothing came back"));
    check(Notification(notification).wait(), Ok(6));
    check(Notification(back).wait(), Err(Error::MissingRight));
    check(copy(back, rights::ALL, 9), Err(Error::HasBadge));
    ok(Notification(back).notify());
    check(Notification(notification).wait(), Ok(6));

    // One with no rights is useless.
    check(ok(call(badged, 0)).message.label, RECEIVED);

    // Sending needs the grant right, and a real handle. The server never notices.
    let mine = ok(copy(badged, rights::SEND, 0));
    check(call(mine, rights::SEND).err(), Some(Error::MissingRight));
    check(call(99, rights::SEND).err(), Some(Error::BadHandle));
    let plain = ok(Endpoint(endpoint).call(Message::default()));
    check(plain.label, 0);

    // Its table fills up in the end. Then the message still arrives, alone.
    let mut sent = 0;
    while ok(call(badged, rights::SEND)).message.label != 0 {
        sent += 1;
        check(sent < abi::HANDLES, true);
    }
    log!("result: {sent} more fit");
    t.destroy(borrower);
}

/// Checks that something takes at least a number of milliseconds.
#[track_caller]
fn takes<T>(milliseconds: u64, f: impl FnOnce() -> T) -> T {
    let start = clock();
    let result = f();
    let time = clock() - start;
    if time < milliseconds {
        crate::fail(format_args!("took {time} ms, expected {milliseconds} ms"));
    }
    result
}

pub fn time_limits(t: &mut Tests) {
    const SHORT: NonZeroU32 = NonZeroU32::new(50).unwrap();
    const LONG: NonZeroU32 = NonZeroU32::new(20_000).unwrap();
    let nothing = Message::default();

    takes(0, || sleep(0));
    takes(50, || sleep(50));

    let raw = ok(make(t.memory, kind::NOTIFICATION));
    let notification = Notification(raw);
    let result = takes(50, || notification.wait_for(SHORT));
    check(result, Err(Error::TimedOut));
    // Bits that come later aren't lost.
    ok(Notification(ok(copy(raw, rights::ALL, 4))).notify());
    check(notification.wait_for(SHORT), Ok(4));

    // Nobody receives, and the call leaves nothing behind for this thread to
    // receive from itself.
    let raw_endpoint = ok(make(t.memory, kind::ENDPOINT));
    let endpoint = Endpoint(raw_endpoint);
    let result = takes(50, || endpoint.call_for(nothing, SHORT));
    check(result, Err(Error::TimedOut));
    let result = takes(50, || endpoint.recv_for(false, SHORT));
    check(result, Err(Error::TimedOut));

    // Calls and bits at once.
    let next = |limit| endpoint.recv_or_wait(false, notification, limit);
    let result = takes(50, || next(Some(SHORT)));
    check(result, Err(Error::TimedOut));
    // Bits that were there before.
    ok(Notification(ok(copy(raw, rights::ALL, 4))).notify());
    check(next(Some(SHORT)), Ok(Event::Bits(4)));
    // Bits that come while it waits.
    let sleeper = t.start(IPC, SLEEP_AND_NOTIFY, &[send(raw, 2)]);
    check(next(None), Ok(Event::Bits(2)));
    check(t.wait(sleeper), Status::Exited(0));
    // A call, which must be answered before anything else.
    let caller = t.start(IPC, CALL_ONCE, &[send(raw_endpoint, 7)]);
    let call = ok(next(None));
    let Event::Call(call) = call else {
        panic!("it got {call:?}");
    };
    check(call.badge, 7);
    check(next(Some(SHORT)), Err(Error::ReplyPending));
    ok(reply(call.message));
    log!("result: {:?}", t.wait(caller));
    // Without the notification there is nothing to wait for.
    let region = ok(make_region(t.memory, 2));
    let gone = Notification(ok(make(region, kind::NOTIFICATION)));
    ok(reset(region));
    let result = endpoint.recv_or_wait(false, gone, None);
    check(result, Err(Error::BadHandle));

    // Now a server takes the call, and answers much later. That answer must not
    // end the next call.
    let server = t.start(IPC, REPLY_TOO_LATE, &[receive(raw_endpoint)]);
    let_others_run();
    let result = takes(50, || endpoint.call_for(nothing, SHORT));
    check(result, Err(Error::TimedOut));
    let request = Message {
        label: 5,
        words: [1, 2, 3, 4],
    };
    let reply = Message {
        label: 0,
        words: [2 ^ 5, 3, 4, 1],
    };
    check(endpoint.call_for(request, LONG), Ok(reply));
    check(t.wait(server), Status::Exited(0));

    // An old limit doesn't end a wait that has none.
    ok(Notification(ok(copy(raw, rights::ALL, 8))).notify());
    check(notification.wait_for(SHORT), Ok(8));
    let grants = [send(raw, 2)];
    let sleeper = t.start(IPC, SLEEP_AND_NOTIFY, &grants);
    check(notification.wait(), Ok(2));
    check(t.wait(sleeper), Status::Exited(0));

    // Threads can be destroyed while they sleep.
    let sleeper = t.start(IPC, SLEEP_AND_NOTIFY, &grants);
    let_others_run();
    t.destroy(sleeper);
    sleep(400);
    check(notification.wait_for(SHORT), Err(Error::TimedOut));
    log!("result: done");
}
