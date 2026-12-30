//! This service's side of a connection to the bus, as bytes.

use crate::NAME;
use alloc::vec::Vec;
use bus_core::{
    BUS,
    wire::{Kind, Message, length},
};

/// The bus said something that makes no sense, or didn't give this service its name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

/// The number of the call that asks for the name.
const REQUEST: u32 = 2;

#[derive(Default)]
pub struct Link {
    incoming: Vec<u8>,
    is_greeted: bool,
    /// Whether this service has its name, so that others find it.
    pub is_named: bool,
    last: u32,
}

impl Link {
    /// What to send first.
    pub fn start(&mut self) -> Vec<u8> {
        // Who this is doesn't matter to our bus, only who introduced it.
        let mut bytes = Vec::from(b"\0AUTH EXTERNAL 30\r\nBEGIN\r\n");
        let call = |member: &str| {
            let mut call = Message::new(Kind::Call);
            call.flags = 0;
            call.destination = Some(BUS.into());
            call.path = Some("/org/freedesktop/DBus".into());
            call.interface = Some(BUS.into());
            call.member = Some(member.into());
            call
        };
        bytes.extend(self.pack(call("Hello")));
        let name = call("RequestName").with_strings(&[NAME]).with_number(0);
        bytes.extend(self.pack(name));
        debug_assert_eq!(self.last, REQUEST);
        bytes
    }

    /// Gives a message its number.
    pub fn pack(&mut self, mut message: Message) -> Vec<u8> {
        // Zero isn't allowed.
        self.last = self.last.checked_add(1).unwrap_or(1);
        message.serial = self.last;
        message.write()
    }

    /// Takes what came, and returns the whole messages in it from other programs.
    pub fn take(&mut self, bytes: &[u8]) -> Result<Vec<Message>, Broken> {
        self.incoming.extend_from_slice(bytes);
        if !self.is_greeted {
            let Some(end) = self.incoming.windows(2).position(|two| two == b"\r\n") else {
                return Ok(Vec::new());
            };
            if !self.incoming.starts_with(b"OK ") {
                return Err(Broken);
            }
            self.incoming.drain(..end + 2);
            self.is_greeted = true;
        }
        let mut messages = Vec::new();
        while let Some(length) = length(&self.incoming).map_err(|_| Broken)?
            && let Some(bytes) = self.incoming.get(..length)
        {
            let message = Message::read(bytes).map_err(|_| Broken)?;
            self.incoming.drain(..length);
            if message.sender.as_deref() != Some(BUS) {
                messages.push(message);
            } else if message.reply_to == Some(REQUEST) {
                const OWNER: u32 = 1;
                if message.kind != Kind::Return || message.reader().u32() != Ok(OWNER) {
                    return Err(Broken);
                }
                self.is_named = true;
            }
        }
        Ok(messages)
    }
}
