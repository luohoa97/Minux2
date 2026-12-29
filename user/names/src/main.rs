//! The name server. It hands out capabilities to services, and shows each client
//! only the names that init registered for it.

#![no_std]
#![no_main]

use abi::rights;
use rt::{
    Extra, Message, Received,
    names::{ADMIN, COMPLETE, LOOKUP, MAX, NOT_FOUND, NOT_YET, Name, OK, REFUSED, REGISTER},
    object::delete,
    service::{self, CALLS},
};

rt::entry!(main);

/// One client's name for a service.
#[derive(Clone, Copy)]
struct Entry {
    client: u64,
    name: Name,
    service: u64,
    /// What the client may do with the service.
    rights: u8,
}

struct Names {
    entries: [Option<Entry>; MAX],
    /// Until this is set, a missing name may still come.
    complete: bool,
}

fn main(_: usize) -> u64 {
    let mut names = Names {
        entries: [None; MAX],
        complete: false,
    };
    if service::ready().is_err() {
        return 1;
    }
    let mut next = CALLS.recv_with(true);
    while let Ok(request) = next {
        let (label, send) = answer(&mut names, request);
        let reply = Message {
            label,
            ..Message::default()
        };
        next = CALLS.reply_recv_with(reply, Extra { send, accept: true });
    }
    1
}

/// Returns the reply's label, and the capability to send with it.
fn answer(names: &mut Names, request: Received) -> (u64, Option<(u64, u8)>) {
    let Received {
        badge,
        message: Message { label, words },
        capability,
    } = request;
    let [a, b, client, share] = words;
    let name = Name([a, b]);
    match (label, capability) {
        (REGISTER, Some(service)) if badge == ADMIN => {
            if let Some(entry) = names.entries.iter_mut().find(|e| e.is_none()) {
                let rights = match share {
                    0 => rights::SEND,
                    _ => rights::SEND | rights::GRANT,
                };
                *entry = Some(Entry {
                    client,
                    name,
                    service,
                    rights,
                });
                return (OK, None);
            }
        }
        (COMPLETE, None) if badge == ADMIN => {
            names.complete = true;
            return (OK, None);
        }
        (LOOKUP, None) if !names.complete => return (NOT_YET, None),
        (LOOKUP, None) => {
            let mut all = names.entries.iter().flatten();
            return match all.find(|e| e.client == badge && e.name == name) {
                Some(entry) => (OK, Some((entry.service, entry.rights))),
                None => (NOT_FOUND, None),
            };
        }
        _ => {}
    }
    // Uninvited capabilities must not fill up the table.
    if let Some(handle) = capability {
        let _ = delete(handle);
    }
    (REFUSED, None)
}
