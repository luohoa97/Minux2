//! The socket that leads to the bus, for D-Bus. A program has one if whoever started it
//! introduced it there, see [`rt::bus`].

use crate::{
    events::{ERROR, HANG_UP, IN, OUT},
    files::Failure,
    news,
};
use alloc::collections::VecDeque;
use core::{
    cell::{Cell, RefCell},
    sync::atomic::{AtomicU32, Ordering::Relaxed},
};
use rt::{Endpoint, bus::Connection, shell::BUS, start};

/// Where programs look for it. There is no such file.
pub const PATH: &[u8] = b"/var/run/bus";

/// The bus keeps the rest until someone reads this.
const MOST_WAITING: usize = 64 << 10;
/// How much goes out in one call.
const MOST_SENT: usize = 64 << 10;

/// Counts how often the bus had news.
static NEWS: AtomicU32 = AtomicU32::new(0);

pub fn has_news() {
    NEWS.fetch_add(1, Relaxed);
}

pub fn is_granted() -> bool {
    start::capability(BUS).is_ok()
}

pub struct Link {
    connection: Connection,
    incoming: RefCell<VecDeque<u8>>,
    /// What [`NEWS`] was when the bus last had nothing, if it did.
    seen: Cell<Option<u32>>,
    is_gone: Cell<bool>,
}

impl Link {
    pub fn new() -> Result<Self, Failure> {
        let given = start::capability(BUS).map_err(|_| Failure::NotAllowed)?;
        let news = news::notification().map_err(|_| Failure::NoMemory)?;
        let connection = Connection::new(Endpoint(given), news, news::BUS);
        Ok(Self {
            connection: connection.map_err(|_| Failure::Refused)?,
            incoming: RefCell::default(),
            seen: Cell::new(None),
            is_gone: Cell::new(false),
        })
    }

    /// Takes what the bus has.
    fn pull(&self) {
        let news = NEWS.load(Relaxed);
        let mut incoming = self.incoming.borrow_mut();
        while self.seen.get() != Some(news) && !self.is_gone.get() && incoming.len() < MOST_WAITING
        {
            match self.connection.read() {
                Ok((_, 0)) => self.seen.set(Some(news)),
                Ok((bytes, count)) => incoming.extend(&bytes[..count]),
                Err(_) => self.is_gone.set(true),
            }
        }
    }

    pub fn ready(&self) -> u32 {
        self.pull();
        match (self.is_gone.get(), self.incoming.borrow().is_empty()) {
            (true, _) => IN | OUT | HANG_UP | ERROR,
            (false, true) => OUT,
            (false, false) => IN | OUT,
        }
    }

    pub fn receive(&self, to: &mut [&mut [u8]]) -> Result<usize, Failure> {
        self.pull();
        let mut incoming = self.incoming.borrow_mut();
        if incoming.is_empty() && !self.is_gone.get() {
            return Err(Failure::TryAgain);
        }
        let room = to.iter_mut().flat_map(|part| part.iter_mut());
        let mut count = 0;
        for byte in room {
            let Some(next) = incoming.pop_front() else {
                break;
            };
            *byte = next;
            count += 1;
        }
        Ok(count)
    }

    /// The bus never makes anyone wait.
    pub fn send(&self, from: &[&[u8]]) -> Result<usize, Failure> {
        let mut bytes = from.concat();
        bytes.truncate(MOST_SENT);
        if self.is_gone.get() || self.connection.write(&bytes).is_err() {
            self.is_gone.set(true);
            return Err(Failure::Disconnected);
        }
        Ok(bytes.len())
    }
}
