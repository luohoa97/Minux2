//! What init gives every program it starts.

use crate::{Endpoint, Event, Extra, Message, Notification, Received, object::delete, reply};
use abi::Error;
use core::num::NonZeroU32;

/// Finds the services this program may use. See [`crate::names`].
pub const NAMES: Endpoint = Endpoint(0);
/// Tells init that this program is ready for calls.
pub const READY: Notification = Notification(1);
/// Where this program receives calls, if it is a service.
pub const CALLS: Calls = Calls(Endpoint(2));
/// The handle of the first extra that init's service list grants. The others
/// follow in order.
pub const EXTRAS: u64 = 3;

/// The badge of a capability that init gives the driver of a service's device, to call that
/// service. The badges of other programs are small numbers.
pub const DRIVER: u64 = 1 << 61;

/// Init sends this now and then, and restarts a service that doesn't answer.
/// [`CALLS`] answers it, so services never see it.
pub const PING: u64 = u64::MAX;

pub fn ready() -> Result<(), Error> {
    READY.notify()
}

/// The endpoint of a service. Works like [`Endpoint`], but also answers init.
#[derive(Clone, Copy)]
pub struct Calls(Endpoint);

impl Calls {
    /// For a program that isn't a service. `endpoint` is a handle with the receive right.
    pub const fn from(endpoint: u64) -> Self {
        Self(Endpoint(endpoint))
    }

    pub fn recv(self) -> Result<Received, Error> {
        self.recv_with(false)
    }

    pub fn recv_with(self, accept: bool) -> Result<Received, Error> {
        self.answer_pings(self.0.recv_with(accept), accept)
    }

    /// Like [`Self::recv_with`], but gives up with [`Error::TimedOut`] after
    /// about this many milliseconds. Answer callers with [`crate::reply`] first.
    pub fn recv_for(self, accept: bool, limit: NonZeroU32) -> Result<Received, Error> {
        loop {
            let next = self.0.recv_for(accept, limit)?;
            if next.message.label != PING {
                return Ok(next);
            }
            if let Some(handle) = next.capability {
                delete(handle)?;
            }
            reply(Message::default())?;
        }
    }

    /// Like [`Endpoint::recv_or_wait`]. Answer callers with [`crate::reply`] first.
    pub fn recv_or_wait(
        self,
        accept: bool,
        notification: Notification,
        limit: Option<NonZeroU32>,
    ) -> Result<Event, Error> {
        loop {
            match self.0.recv_or_wait(accept, notification, limit)? {
                Event::Call(request) if request.message.label == PING => {
                    if let Some(handle) = request.capability {
                        delete(handle)?;
                    }
                    reply(Message::default())?;
                }
                event => return Ok(event),
            }
        }
    }

    pub fn reply_recv(self, reply: Message) -> Result<Received, Error> {
        self.reply_recv_with(reply, Extra::default())
    }

    pub fn reply_recv_with(self, reply: Message, extra: Extra) -> Result<Received, Error> {
        self.answer_pings(self.0.reply_recv_with(reply, extra), extra.accept)
    }

    fn answer_pings(
        self,
        mut next: Result<Received, Error>,
        accept: bool,
    ) -> Result<Received, Error> {
        while let Ok(request) = next
            && request.message.label == PING
        {
            // Anyone can send this, with a capability that nobody wants.
            if let Some(handle) = request.capability {
                delete(handle)?;
            }
            let extra = Extra { send: None, accept };
            next = self.0.reply_recv_with(Message::default(), extra);
        }
        next
    }
}
