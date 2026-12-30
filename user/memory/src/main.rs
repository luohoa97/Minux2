//! The memory service. It has all memory that init doesn't set aside for something, and
//! gives programs more while they run. See [`rt::pool`].
//!
//! It never looks into the memory, and couldn't: it has no address space to map it in.

#![no_std]
#![no_main]

use abi::rights;
use memory_core::{Name, Opener, Pool, Refusal};
use rt::{
    Extra, Log, Message, Received,
    object::{copy, delete, make_region, region_at, reset},
    pool::{
        ACCOUNT, END, ENDER, ENDER_OF, GIVE_BACK, NO_LIMIT, NOTHING_LEFT, OK, OPEN, OWN, PIECE,
        REFUSED, ROOT, SETTLE, STILL_USED, TAKE, USABLE, USAGE, VIEWER, VIEWER_OF,
    },
    reply_with,
    service::{self, CALLS, EXTRAS},
    shell::POOL_MEMORY,
    start,
};

rt::entry!(main);

/// Enough for 8 GB. This service does nothing with more than that.
const PIECES: usize = 16384;
/// One of so many is only for the services that init starts, so that nobody can take the last memory
/// from the desktop.
const RESERVE: u32 = 32;
/// The kernel tells init about no more regions than this.
const REGIONS: usize = 16;

const LOG: Log = Log(EXTRAS);
/// Where programs call this service, to make capabilities for them.
const OWN_ENDPOINT: u64 = EXTRAS + 1;

/// A region that was cut into pieces.
#[derive(Clone, Copy)]
struct Region {
    handle: u64,
    /// The numbers of its first piece, and of the one after the last.
    first: usize,
    end: usize,
}

struct Memory {
    regions: [Option<Region>; REGIONS],
}

impl Memory {
    /// The region around a piece, which only this service has.
    fn around(&self, number: usize) -> Option<u64> {
        let mut regions = self.regions.iter().flatten();
        let region = regions.find(|region| (region.first..region.end).contains(&number))?;
        let offset = 1 + (number - region.first) as u64 * PIECE;
        region_at(region.handle, offset).ok()
    }

    /// Destroys everything in a piece, unless something else still uses it.
    fn clear(&self, number: usize) -> bool {
        let Some(around) = self.around(number) else {
            return false;
        };
        let result = reset(around);
        let _ = delete(around);
        result.is_ok()
    }

    /// Makes the region that a program gets. When it goes, so does every copy of its
    /// capability.
    fn make(&self, number: usize) -> Option<u64> {
        let around = self.around(number)?;
        let region = make_region(around, PIECE - 1);
        let _ = delete(around);
        region.ok()
    }
}

/// Without this in one place, the stack would overflow.
static mut POOL: Pool<PIECES> = Pool::new();

/// With argument 1, for tests, it ends when it has to refuse someone memory.
fn main(argument: usize) -> u64 {
    let pool = &raw mut POOL;
    // SAFETY: there is only one thread, and it comes here once.
    let pool = unsafe { &mut *pool };
    let mut memory = Memory {
        regions: [None; REGIONS],
    };
    let mut total = 0;
    let given = start::page().capabilities();
    let given = given.filter(|(name, _)| *name == POOL_MEMORY);
    for ((_, handle), place) in given.zip(&mut memory.regions) {
        let first = total;
        while let Ok(piece) = make_region(handle, PIECE) {
            if delete(piece).is_err() || pool.add().is_none() {
                break;
            }
            total += 1;
        }
        *place = Some(Region {
            handle,
            first,
            end: total,
        });
    }
    pool.set_reserve(total as u32 / RESERVE);
    let _ = LOG.line(format_args!(
        "memory: {} MiB for programs",
        (total as u64 * USABLE) >> 8
    ));
    if service::ready().is_err() {
        return 1;
    }
    while let Ok(request) = CALLS.recv() {
        let (message, send) = answer(pool, &memory, request);
        let refused = matches!(message.label, REFUSED | NOTHING_LEFT);
        let extra = Extra {
            send: send.map(|handle| (handle, rights::ALL)),
            accept: false,
        };
        // If this fails, the caller is gone, and its memory goes back with its account.
        let _ = reply_with(message, extra);
        if let Some(handle) = send {
            let _ = delete(handle);
        }
        if argument == 1 && refused {
            break;
        }
    }
    1
}

fn answer(
    pool: &mut Pool<PIECES>,
    memory: &Memory,
    Received { badge, message, .. }: Received,
) -> (Message, Option<u64>) {
    let Message { label, words } = message;
    let [a, ..] = words;
    let clear = |number| memory.clear(number);
    let caller = match badge {
        ROOT => Opener::Root,
        // It stands in for the opener, but only to end this one account.
        badge if badge & ENDER != 0 => {
            let name = Name::from_number(badge & !ENDER);
            let ended = match (label, pool.opener(name)) {
                (END, Some(opener)) => pool.end(opener, name, clear),
                _ => Err(Refusal::NotAllowed),
            };
            let label = match ended {
                Ok(0) => OK,
                Ok(_) => STILL_USED,
                Err(_) => REFUSED,
            };
            return (labelled(label), None);
        }
        // All that it can do is look.
        badge if badge & VIEWER != 0 => {
            let held = match label {
                USAGE => pool.held(Name::from_number(badge & !VIEWER)),
                _ => None,
            };
            let answer = held.map_or(labelled(REFUSED), |pieces| Message {
                label: OK,
                words: [u64::from(pieces) * USABLE, 0, 0, 0],
            });
            return (answer, None);
        }
        // Those that init gives out for other things are no accounts, so it finds none.
        badge => Opener::Account(Name::from_number(badge & !ACCOUNT)),
    };
    let result = match (label, caller) {
        (OPEN, _) => {
            let limit = match a {
                NO_LIMIT => u32::MAX,
                frames => u32::try_from(frames.div_ceil(USABLE)).unwrap_or(u32::MAX),
            };
            pool.open(caller, limit).and_then(|name| {
                let keep = rights::SEND | rights::GRANT;
                match copy(OWN_ENDPOINT, keep, ACCOUNT | name.number()) {
                    Ok(account) => Ok(([name.number(), 0, 0, 0], Some(account))),
                    Err(_) => {
                        let _ = pool.end(caller, name, clear);
                        Err(Refusal::NothingLeft)
                    }
                }
            })
        }
        (END, _) => match pool.end(caller, Name::from_number(a), clear) {
            Ok(0) => Ok(([0; 4], None)),
            Ok(_) => return (labelled(STILL_USED), None),
            Err(refusal) => Err(refusal),
        },
        (ENDER_OF, _) => match pool.opener(Name::from_number(a)) {
            Some(opener) if opener == caller => {
                match copy(OWN_ENDPOINT, rights::SEND | rights::GRANT, ENDER | a) {
                    Ok(ender) => Ok(([0; 4], Some(ender))),
                    Err(_) => Err(Refusal::NothingLeft),
                }
            }
            _ => Err(Refusal::NotAllowed),
        },
        (VIEWER_OF, _) => {
            let number = match caller {
                Opener::Account(name) if a == OWN => name.number(),
                _ => a,
            };
            let name = Name::from_number(number);
            let may = caller == Opener::Account(name) || pool.opener(name) == Some(caller);
            match may && pool.opener(name).is_some() {
                true => match copy(OWN_ENDPOINT, rights::SEND | rights::GRANT, VIEWER | number) {
                    Ok(viewer) => Ok(([0; 4], Some(viewer))),
                    Err(_) => Err(Refusal::NothingLeft),
                },
                false => Err(Refusal::NotAllowed),
            }
        }
        (SETTLE, Opener::Root) => match pool.settle(clear) {
            0 => Ok(([0; 4], None)),
            _ => return (labelled(STILL_USED), None),
        },
        (TAKE, Opener::Account(name)) if badge & ACCOUNT != 0 => match u32::try_from(a) {
            Ok(mark) => pool.take(name, mark, clear).and_then(|number| {
                let region = memory.make(number).ok_or(Refusal::NothingLeft)?;
                Ok(([0; 4], Some(region)))
            }),
            Err(_) => Err(Refusal::NotAllowed),
        },
        (GIVE_BACK, Opener::Account(name)) => match u32::try_from(a) {
            Ok(mark) => match pool.give_back(name, mark, clear) {
                Ok(0) => Ok(([0; 4], None)),
                Ok(_) => return (labelled(STILL_USED), None),
                Err(refusal) => Err(refusal),
            },
            Err(_) => Err(Refusal::NotAllowed),
        },
        (USAGE, Opener::Account(name)) => pool.usage(name, clear).map(|usage| {
            let words = [usage.total, usage.free, usage.own, usage.available];
            (words.map(|pieces| u64::from(pieces) * USABLE), None)
        }),
        _ => Err(Refusal::NotAllowed),
    };
    match result {
        Ok((words, send)) => (Message { label: OK, words }, send),
        Err(Refusal::NothingLeft) => (labelled(NOTHING_LEFT), None),
        Err(Refusal::NotAllowed) => (labelled(REFUSED), None),
    }
}

fn labelled(label: u64) -> Message {
    Message {
        label,
        ..Message::default()
    }
}
