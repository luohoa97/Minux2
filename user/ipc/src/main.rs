//! Servers and clients for the IPC tests in `tests`. The argument picks the
//! role. Exit code 0 means all went as expected, unless a role says otherwise.

#![no_std]
#![no_main]

use abi::Error;
use core::arch::asm;
use rt::{Endpoint, Extra, Message, Notification, Received, sleep};

rt::entry!(main);

/// The handles the tests give out.
const FIRST: Endpoint = Endpoint(0);
const SECOND: Endpoint = Endpoint(1);
const NOTIFICATION: Notification = Notification(0);

const CALLS: u64 = 200;
const STOP: u64 = u64::MAX;

fn main(role: usize) -> u64 {
    match role {
        0 => serve(),
        1 => client(),
        2 => stop_server(),
        3 => receive_and_exit(),
        4 => receive_and_crash(),
        5 => expect_disconnect(),
        6 => misuse(),
        7 => NOTIFICATION.wait().unwrap_or(0),
        8 => notify_twice(),
        9 => forward(),
        10 => FIRST
            .call(Message::default())
            .map_or(1, |reply| reply.label),
        11 => reply_late(),
        12 => borrow(),
        13 => reply_too_late(),
        14 => {
            sleep(300);
            u64::from(NOTIFICATION.notify().is_err())
        }
        _ => 1,
    }
}

fn message(seed: u64) -> Message {
    let word = |n: u32| seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(n * 13);
    Message {
        label: seed,
        words: [word(1), word(2), word(3), word(4)],
    }
}

/// What the server makes of a request. It depends on every register.
fn answer(badge: u64, request: Message) -> Message {
    let [a, b, c, d] = request.words;
    Message {
        label: badge,
        words: [b ^ request.label, c, d, a],
    }
}

/// Serves until told to stop. The exit code sums up every message it got, in a
/// way that doesn't depend on their order.
fn serve() -> u64 {
    let mut sum = 0_u64;
    let mut next = FIRST.recv();
    while let Ok(Received {
        badge,
        message: request,
        ..
    }) = next
    {
        if request.label == STOP {
            let _ = rt::reply(Message::default());
            return sum;
        }
        let reply = answer(badge, request);
        for word in reply.words {
            sum = sum.wrapping_add(word.wrapping_mul(2 * badge + 1));
        }
        next = FIRST.reply_recv(reply);
    }
    0
}

/// Calls the server many times and checks each reply. The exit code is the
/// badge that the server saw.
fn client() -> u64 {
    let mut badge = None;
    for seed in 0..CALLS {
        let request = message(seed);
        let Ok(reply) = FIRST.call(request) else {
            return 1000;
        };
        let badge = *badge.get_or_insert(reply.label);
        if reply != answer(badge, request) {
            return 1001;
        }
    }
    badge.unwrap_or(1002)
}

fn stop_server() -> u64 {
    let stop = Message {
        label: STOP,
        ..Message::default()
    };
    u64::from(FIRST.call(stop) != Ok(Message::default()))
}

fn receive_and_exit() -> u64 {
    u64::from(FIRST.recv().is_err())
}

fn receive_and_crash() -> u64 {
    let _ = FIRST.recv();
    // SAFETY: ends the program.
    unsafe { asm!("ud2", options(noreturn)) }
}

fn expect_disconnect() -> u64 {
    u64::from(FIRST.call(message(1)) != Err(Error::Disconnected))
}

/// Has an endpoint it may only call, one it may only receive from, and a
/// notification with no rights.
fn misuse() -> u64 {
    const NOTHING: u64 = 9;
    let empty = Message::default();
    let powerless = Notification(2);
    let results = [
        FIRST.recv().map(|_| ()) == Err(Error::MissingRight),
        FIRST.reply_recv(empty).map(|_| ()) == Err(Error::MissingRight),
        SECOND.call(empty).map(|_| ()) == Err(Error::MissingRight),
        powerless.notify() == Err(Error::MissingRight),
        powerless.wait() == Err(Error::MissingRight),
        // The right kind of right on the wrong kind of object.
        Notification(FIRST.0).notify() == Err(Error::BadHandle),
        Notification(SECOND.0).wait() == Err(Error::BadHandle),
        rt::Log(FIRST.0).write("x") == Err(Error::BadHandle),
        Endpoint(NOTHING).call(empty).map(|_| ()) == Err(Error::BadHandle),
        Endpoint(u64::MAX).recv().map(|_| ()) == Err(Error::BadHandle),
        rt::reply(empty) == Err(Error::NoCaller),
    ];
    results
        .iter()
        .position(|ok| !ok)
        .map_or(0, |i| 10 + i as u64)
}

fn notify_twice() -> u64 {
    let first = NOTIFICATION.notify();
    u64::from(first.and_then(|()| NOTIFICATION.notify()).is_err())
}

/// Answers one call by calling another server first.
fn forward() -> u64 {
    let Ok(Received {
        message: request, ..
    }) = FIRST.recv()
    else {
        return 1;
    };
    let Ok(reply) = SECOND.call(request) else {
        return 2;
    };
    u64::from(rt::reply(reply).is_err())
}

/// Tries to take a second call before it answers the first.
fn reply_late() -> u64 {
    let Ok(Received { badge, .. }) = FIRST.recv() else {
        return 1;
    };
    if FIRST.recv().map(|_| ()) != Err(Error::ReplyPending) {
        return 2;
    }
    let reply = Message {
        label: badge,
        ..Message::default()
    };
    if rt::reply(reply).is_err() {
        return 3;
    }
    // One call, one reply.
    u64::from(rt::reply(reply) != Err(Error::NoCaller))
}

/// Answers its first caller long after that gave up, and the next one in time.
fn reply_too_late() -> u64 {
    if FIRST.recv().is_err() {
        return 1;
    }
    sleep(300);
    let reply = message(1);
    if rt::reply(reply) != Err(Error::NoCaller) {
        return 2;
    }
    let Ok(Received {
        message: request, ..
    }) = FIRST.recv()
    else {
        return 3;
    };
    u64::from(rt::reply(answer(0, request)).is_err())
}

/// Takes capabilities to a notification out of messages. The reply's label says
/// what it could do with each, and it tries to send the capability back.
fn borrow() -> u64 {
    let mut next = FIRST.recv_with(true);
    while let Ok(Received { capability, .. }) = next {
        let Some(handle) = capability else {
            next = FIRST.reply_recv_with(
                Message::default(),
                Extra {
                    send: None,
                    accept: true,
                },
            );
            continue;
        };
        let notification = Notification(handle);
        let notified = notification.notify().is_ok();
        // It never gets the right to receive.
        let waited = notification.wait() != Err(Error::MissingRight);
        let reply = Message {
            label: 1 | u64::from(notified) << 1 | u64::from(waited) << 2,
            ..Message::default()
        };
        let back = |send| Extra { send, accept: true };
        next = FIRST.reply_recv_with(reply, back(Some((handle, abi::rights::ALL))));
        if next == Err(Error::MissingRight) {
            // It may not pass this one on, and the caller still waits.
            next = FIRST.reply_recv_with(reply, back(None));
        }
    }
    0
}
