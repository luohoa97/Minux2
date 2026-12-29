//! A connection to the compositor, as [`rt::compositor`] describes.

use abi::{Error, FRAME_SIZE, access, kind, rights};
use rt::{
    Endpoint, Extra, Message, Notification,
    compositor::{CONNECT, FRAME, OK, RING_FRAMES, Receiver, Sender, WAKE, program_side},
    loader::add_tables,
    object::{copy, delete, make, map},
};
use wayland::wire::{MAX_MESSAGE, Writer};

/// Nothing else in the program uses addresses from here on.
const START: u64 = 0x30_0000_0000;

/// The bit of the notification that says that there are new events.
pub const EVENTS: u64 = 1 << 0;

/// Memory shared with the compositor.
struct Shared {
    /// The connection.
    endpoint: Endpoint,
    space: u64,
    memory: u64,
    end: u64,
}

pub struct Connection {
    shared: Shared,
    requests: Sender,
    events: Receiver,
    notification: u64,
    /// Whether there are requests that the compositor doesn't know of.
    has_news: bool,
}

impl Connection {
    /// `space` is the program's own address space, and `memory` is untyped
    /// memory for page tables and a notification.
    ///
    /// # Safety
    /// Only one connection may ever exist, because it uses fixed addresses.
    pub unsafe fn new(compositor: Endpoint, space: u64, memory: u64) -> Result<Self, Error> {
        let notification = make(memory, kind::NOTIFICATION)?;
        let theirs = copy(notification, rights::ALL, EVENTS)?;
        let extra = Extra {
            send: Some((theirs, rights::SEND)),
            accept: true,
        };
        let connection = ask(compositor, CONNECT, extra)?;
        delete(theirs)?;
        let mut shared = Shared {
            endpoint: Endpoint(connection.ok_or(Error::BadArgument)?),
            space,
            memory,
            end: START,
        };
        let address = shared.add(RING_FRAMES)?;
        // SAFETY: the frames were just mapped there, nothing unmaps them, and
        // nothing else uses them.
        let (requests, events) = unsafe { program_side(address) };
        Ok(Self {
            shared,
            requests,
            events,
            notification,
            has_news: false,
        })
    }

    /// A notification that also wakes this program up, with other bits than
    /// [`EVENTS`].
    pub fn notification(&self) -> Notification {
        Notification(self.notification)
    }

    /// Maps zeroed memory that the compositor can read. The next
    /// `wl_shm.create_pool` is for all of it. Returns the address.
    pub fn share(&mut self, bytes: u64) -> Result<u64, Error> {
        // What was sent before must not take these frames.
        self.flush()?;
        self.shared.add(bytes.div_ceil(FRAME_SIZE))
    }

    pub fn send(&mut self, mut request: Writer) -> Result<(), Error> {
        let request = request.finish();
        self.has_news = true;
        if self.requests.send(request) {
            return Ok(());
        }
        // Afterwards all of it is free again.
        self.flush()?;
        self.has_news = true;
        match self.requests.send(request) {
            true => Ok(()),
            false => Err(Error::Disconnected),
        }
    }

    /// Lets the compositor handle all requests.
    pub fn flush(&mut self) -> Result<(), Error> {
        if core::mem::take(&mut self.has_news) {
            // If this is refused, there may be an event that says why.
            self.shared.endpoint.call(Message {
                label: WAKE,
                ..Message::default()
            })?;
        }
        Ok(())
    }

    pub fn next_event<'a>(
        &mut self,
        buffer: &'a mut [u32; MAX_MESSAGE],
    ) -> Result<Option<&'a [u32]>, Error> {
        self.events.receive(buffer).map_err(|_| Error::Disconnected)
    }
}

impl Shared {
    /// Maps more frames after the others.
    fn add(&mut self, frames: u64) -> Result<u64, Error> {
        let start = self.end;
        for _ in 0..frames {
            let extra = Extra {
                send: None,
                accept: true,
            };
            let frame = ask(self.endpoint, FRAME, extra)?.ok_or(Error::OutOfMemory)?;
            // SAFETY: nothing uses this address yet. Others can write to the
            // rings, which only `rt::compositor` accesses.
            let map = || unsafe { map(self.space, frame, self.end, access::READ_WRITE) };
            match map() {
                Err(Error::NoPageTable) => {
                    add_tables(self.memory, self.space, self.end)?;
                    map()?;
                }
                result => result?,
            }
            delete(frame)?;
            self.end += FRAME_SIZE;
        }
        Ok(start)
    }
}

/// Asks for a capability.
fn ask(endpoint: Endpoint, label: u64, extra: Extra) -> Result<Option<u64>, Error> {
    let message = Message {
        label,
        ..Message::default()
    };
    let reply = endpoint.call_with(message, extra)?;
    match reply.message.label {
        OK => Ok(reply.capability),
        _ => Err(Error::OutOfMemory),
    }
}
