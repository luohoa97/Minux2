//! How to talk to the network service.
//!
//! A program can only reach the hosts that someone handed it a capability for, which
//! is called a grant here. A grant has [rules](#rules), and [`SHARE`] makes another
//! one that allows less, for another program.
//!
//! A program calls [`CONNECT`] on its grant, and [`FRAME`] for each frame of a buffer
//! that it shares with the service. Names and data go through there. No call waits
//! for the network. Whether a stream is ready is in memory that the program can read, so it
//! doesn't need a call to look at hundreds of them. Those that can't go on yet return [`Failure::NotYet`], and the
//! service sends a notification when it's worth trying again. [`Network`] does all
//! that.
//!
//! When a program ends, the service notices, and closes everything it had.
//!
//! # Rules
//!
//! Text, with a space between two rules. Each is one of these, and all but the first
//! two can have a colon and a port at the end. Without a port, a rule also allows to
//! ping.
//!
//! - `*`: everything.
//! - `internet`: every public address, and every name.
//! - `example.com`: this name, and the public addresses that it leads to.
//! - `10.0.2.2` or `10.0.2.0/24`: these addresses.
//!
//! A program can only ask for the addresses of names that it may reach, because the
//! question alone could tell someone something. Names never lead to private addresses
//! such as this computer's own network, except with `*`. Otherwise, whoever has a name
//! could point it there.

use crate::{
    Endpoint, Extra, Message, Notification, clock,
    files::copy,
    loader::{add_tables, write_shared},
    object::{self, Source, delete, make, map},
};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use core::{net::Ipv4Addr, num::NonZeroU32};
pub use net_protocol::*;

/// An open stream. Only means something to the connection it's from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stream(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pong {
    pub from: Ipv4Addr,
    pub number: u16,
    /// In milliseconds, in steps of [`abi::CLOCK_STEP`].
    pub time: u64,
    pub length: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Addresses {
    all: [Ipv4Addr; MAX_ADDRESSES],
    count: usize,
}

impl Addresses {
    pub fn as_slice(&self) -> &[Ipv4Addr] {
        &self.all[..self.count]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub router: Ipv4Addr,
    pub names: Ipv4Addr,
}

/// A program's connection to the network service.
pub struct Network {
    connection: Endpoint,
    buffer: *mut u8,
}

impl Network {
    /// Connects with a grant. `memory` pays for some page tables. The service sets the
    /// `bits` of `news`, which must be this program's own, because it's how the service
    /// finds out that the program ended.
    ///
    /// # Safety
    /// Nothing in this program may use the [`ALL_FRAMES`] pages from `address` on, ever.
    /// It must be the start of a page.
    pub unsafe fn connect(
        grant: Endpoint,
        (news, bits): (Notification, u64),
        space: u64,
        memory: impl Source,
        address: u64,
    ) -> Result<Self, Failure> {
        let ask = |endpoint: Endpoint, label, send| {
            let request = Message {
                label,
                ..Message::default()
            };
            let reply = endpoint.call_with(request, Extra { send, accept: true })?;
            check(reply.message)?;
            reply.capability.ok_or(Failure::Unreachable)
        };
        let news = object::copy(news.0, rights::SEND | rights::GRANT, bits)?;
        let connection = ask(grant, CONNECT, Some((news, rights::SEND)));
        delete(news)?;
        let connection = Endpoint(connection?);
        for page in 0..ALL_FRAMES {
            let frame = ask(connection, FRAME, None)?;
            let address = address + page * FRAME_SIZE;
            let access = match page {
                ..BUFFER_FRAMES => access::READ_WRITE,
                _ => access::READ,
            };
            // SAFETY: the caller promises that the addresses are free.
            let map = || unsafe { map(space, frame, address, access) };
            match map() {
                Err(Error::NoPageTable) => {
                    add_tables(memory, space, address)?;
                    map()?;
                }
                result => result?,
            }
            delete(frame)?;
        }
        Ok(Self {
            connection,
            buffer: address as *mut u8,
        })
    }

    fn call(&mut self, label: u64, words: [u64; 4]) -> Result<[u64; 4], Failure> {
        check(self.connection.call(Message { label, words })?)
    }

    fn put(&mut self, data: &[u8]) {
        assert!(data.len() <= BUFFER_SIZE);
        // SAFETY: the buffer is mapped, and there are no references to it.
        unsafe { copy(data.as_ptr(), self.buffer, data.len()) };
    }

    /// Asks for the addresses of a name.
    pub fn resolve(&mut self, name: &str) -> Result<Addresses, Failure> {
        if name.len() > MAX_NAME {
            return Err(Failure::BadArgument);
        }
        self.put(name.as_bytes());
        let [count, a, b, _] = self.call(RESOLVE, [name.len() as u64, 0, 0, 0])?;
        let all = [a, a >> 32, b, b >> 32].map(|word| Ipv4Addr::from_bits(word as u32));
        Ok(Addresses {
            all,
            count: (count as usize).min(MAX_ADDRESSES),
        })
    }

    pub fn open(&mut self, address: Ipv4Addr, port: u16) -> Result<Stream, Failure> {
        let [stream, ..] = self.call(OPEN, [address.to_bits().into(), port.into(), 0, 0])?;
        Ok(Stream(stream))
    }

    /// Returns [`flags`], or why the stream failed.
    pub fn state(&mut self, stream: Stream) -> Result<u64, Failure> {
        let shown = match usize::try_from(stream.0) {
            Ok(number @ ..MAX_STATES) => {
                let place = self.buffer.wrapping_add(BUFFER_SIZE + number);
                // SAFETY: that page is mapped too, and there are no references to it.
                u64::from(unsafe { place.read_volatile() })
            }
            _ => 0,
        };
        if shown & flags::KNOWN != 0 {
            return Ok(shown & !flags::KNOWN);
        }
        self.call(STATE, [stream.0, 0, 0, 0])
            .map(|[flags, ..]| flags)
    }

    /// Returns how many bytes it took, which is at least one, if there are any.
    pub fn send(&mut self, stream: Stream, data: &[u8]) -> Result<usize, Failure> {
        let data = &data[..data.len().min(BUFFER_SIZE)];
        self.put(data);
        let [count, ..] = self.call(SEND, [stream.0, data.len() as u64, 0, 0])?;
        Ok((count as usize).min(data.len()))
    }

    /// Returns how many bytes there were, which is 0 only at the end.
    pub fn receive(&mut self, stream: Stream, data: &mut [u8]) -> Result<usize, Failure> {
        let room = data.len().min(BUFFER_SIZE);
        let [count, ..] = self.call(RECEIVE, [stream.0, room as u64, 0, 0])?;
        let count = (count as usize).min(room);
        // SAFETY: as in `put`.
        unsafe { copy(self.buffer, data.as_mut_ptr(), count) };
        Ok(count)
    }

    pub fn finish(&mut self, stream: Stream) -> Result<(), Failure> {
        self.call(FINISH, [stream.0, 0, 0, 0]).map(|_| ())
    }

    pub fn close(&mut self, stream: Stream) -> Result<(), Failure> {
        self.call(CLOSE, [stream.0, 0, 0, 0]).map(|_| ())
    }

    pub fn ping(&mut self, to: Ipv4Addr, number: u16, data: &[u8]) -> Result<(), Failure> {
        if data.len() > MAX_PING {
            return Err(Failure::BadArgument);
        }
        self.put(data);
        let words = [to.to_bits().into(), number.into(), data.len() as u64, 0];
        self.call(PING, words).map(|_| ())
    }

    pub fn pong(&mut self) -> Result<Pong, Failure> {
        let [from, number, time, length] = self.call(PONG, [0; 4])?;
        Ok(Pong {
            from: Ipv4Addr::from_bits(from as u32),
            number: number as u16,
            time,
            length: length as usize,
        })
    }

    pub fn settings(&mut self) -> Result<Settings, Failure> {
        let [address, prefix, router, names] = self.call(ADDRESS, [0; 4])?;
        let read = |word: u64| Ipv4Addr::from_bits(word as u32);
        Ok(Settings {
            address: read(address),
            prefix: prefix as u8,
            router: read(router),
            names: read(names),
        })
    }

    /// Repeats a call until it returns something else than [`Failure::NotYet`]. Gives up
    /// after some milliseconds.
    pub fn wait<R>(
        &mut self,
        news: Notification,
        limit: u64,
        mut call: impl FnMut(&mut Self) -> Result<R, Failure>,
    ) -> Result<R, Failure> {
        let end = clock() + limit;
        loop {
            match call(self) {
                Err(Failure::NotYet) => {}
                result => return result,
            }
            let left = end.saturating_sub(clock()).min(u32::MAX.into()) as u32;
            let left = NonZeroU32::new(left).ok_or(Failure::TimedOut)?;
            match news.wait_for(left) {
                Ok(_) | Err(Error::TimedOut) => {}
                Err(error) => return Err(error.into()),
            }
        }
    }
}

fn check(reply: Message) -> Result<[u64; 4], Failure> {
    match reply.label {
        OK => Ok(reply.words),
        label => Err(Failure::from_label(label)),
    }
}

/// Makes a grant that allows less, to hand to another program. It works until `region`,
/// which pays for a frame, is reset. [`crate::loader::WINDOW`] must have page tables.
pub fn share(
    grant: Endpoint,
    rules: &str,
    space: u64,
    region: impl Source,
) -> Result<u64, Failure> {
    if rules.len() > MAX_RULES {
        return Err(Failure::BadArgument);
    }
    let frame = make(region, kind::FRAME)?;
    if let Err(error) = write_shared(space, frame, rules.as_bytes()) {
        delete(frame)?;
        return Err(error.into());
    }
    let request = Message {
        label: SHARE,
        words: [rules.len() as u64, 0, 0, 0],
    };
    let extra = Extra {
        send: Some((frame, rights::READ)),
        accept: true,
    };
    let reply = grant.call_with(request, extra);
    delete(frame)?;
    let reply = reply?;
    check(reply.message)?;
    reply.capability.ok_or(Failure::Unreachable)
}

/// Asks for a grant, with the [`ROOT`] capability. There is none if the rules make no
/// sense.
pub fn grant(root: Endpoint, rules: &str, limit: NonZeroU32) -> Result<Option<u64>, Error> {
    let mut bytes = [0; MAX_ROOT_RULES];
    let Some(place) = bytes.get_mut(..rules.len()) else {
        return Ok(None);
    };
    place.copy_from_slice(rules.as_bytes());
    let words = bytes.as_chunks().0;
    let request = Message {
        label: GRANT,
        words: core::array::from_fn(|i| u64::from_le_bytes(words[i])),
    };
    let extra = Extra {
        send: None,
        accept: true,
    };
    let reply = root.call_with_for(request, extra, limit)?;
    Ok(reply.capability.filter(|_| reply.message.label == OK))
}
