//! How to talk to the name server.
//!
//! It knows each client by its badge, and only shows it the names that init
//! registered for that client.

use crate::{Endpoint, Extra, Message, service, sleep};
use abi::Error;

/// How many names there can be for all clients together. Each takes one of the name
/// server's handles.
pub const MAX: usize = 192;

pub const LOOKUP: u64 = 1;
pub const REGISTER: u64 = 2;
/// Says that every name is registered.
pub const COMPLETE: u64 = 3;

/// Reply labels.
pub const OK: u64 = 0;
pub const NOT_FOUND: u64 = 1;
pub const REFUSED: u64 = 2;
/// The name server just started and doesn't know every name yet.
pub const NOT_YET: u64 = 3;

/// The badge that may register names.
pub const ADMIN: u64 = u64::MAX;

/// A name of up to 16 bytes, padded with zeros.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Name(pub [u64; 2]);

impl Name {
    /// Panics if the name is too long.
    pub fn new(name: &str) -> Self {
        let mut bytes = [0; 16];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        let (words, _) = bytes.as_chunks::<8>();
        Self([u64::from_le_bytes(words[0]), u64::from_le_bytes(words[1])])
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum LookupError {
    /// There is no such service, or this program may not use it. The name
    /// server doesn't say which.
    NotFound,
    Ipc(Error),
}

/// Finds a service that this program may use.
pub fn look_up(name: &str) -> Result<Endpoint, LookupError> {
    let Name([a, b]) = Name::new(name);
    let request = Message {
        label: LOOKUP,
        words: [a, b, 0, 0],
    };
    let extra = Extra {
        send: None,
        accept: true,
    };
    loop {
        let reply = service::NAMES
            .call_with(request, extra)
            .map_err(LookupError::Ipc)?;
        match (reply.message.label, reply.capability) {
            (OK, Some(handle)) => return Ok(Endpoint(handle)),
            (NOT_YET, _) => sleep(1),
            _ => return Err(LookupError::NotFound),
        }
    }
}

/// Lets the client with a certain badge find `service` under a name, and also
/// pass it on to others if `share` is set. Needs the [`ADMIN`] badge.
pub fn register(
    names: Endpoint,
    client: u64,
    name: &str,
    service: u64,
    share: bool,
) -> Result<(), Error> {
    let Name([a, b]) = Name::new(name);
    let request = Message {
        label: REGISTER,
        words: [a, b, client, share.into()],
    };
    let extra = Extra {
        send: Some((service, abi::rights::SEND | abi::rights::GRANT)),
        accept: false,
    };
    match names.call_with(request, extra)?.message.label {
        OK => Ok(()),
        _ => Err(Error::TableFull),
    }
}

/// Lets the name server answer lookups. Needs the [`ADMIN`] badge.
pub fn complete(names: Endpoint) -> Result<(), Error> {
    let request = Message {
        label: COMPLETE,
        ..Message::default()
    };
    names.call(request).map(|_| ())
}
