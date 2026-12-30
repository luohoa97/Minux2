//! Has the desktop show a window for one of our services, over the bus. It has no part in what
//! a program gets: it says what the user chose, and the service does the rest. What they say to
//! each other is in [`bus_core::desktop`].

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use abi::{Error, kind};
use alloc::vec::Vec;
use bus_core::{
    BUS, desktop,
    wire::{self, Invalid, Kind, Message},
};
use rt::{
    Endpoint, Notification,
    bus::{Connection, Refused},
    object::make,
};

pub struct Desktop {
    /// Who shows the window.
    name: &'static str,
    bus: Connection,
    /// The number of the last message that this sent.
    serial: u32,
    /// The one that opened the window, if there is one. Also the window's own number.
    asked: Option<u32>,
    incoming: Vec<u8>,
    /// Whether the bus answered the login, which ends with a line of text.
    is_known: bool,
}

/// The bus is gone, or ended the connection. When the service starts again, it gets another one.
fn gone(_: Refused) -> Error {
    Error::Disconnected
}

fn garbled(_: Invalid) -> Error {
    Error::Disconnected
}

impl Desktop {
    /// `memory` is the service's own pool, for a notification.
    pub fn connect(name: &'static str, bus: Endpoint, memory: u64) -> Result<Self, Error> {
        let news = Notification(make(memory, kind::NOTIFICATION)?);
        let mut this = Self {
            name,
            bus: Connection::new(bus, news, 1).map_err(gone)?,
            serial: 0,
            asked: None,
            incoming: Vec::new(),
            is_known: false,
        };
        let login = b"\0AUTH EXTERNAL 30\r\nBEGIN\r\n";
        this.bus.write(login).map_err(gone)?;
        let mut hello = Message::new(Kind::Call);
        hello.flags = 0;
        hello.destination = Some(BUS.into());
        hello.path = Some("/org/freedesktop/DBus".into());
        hello.interface = Some(BUS.into());
        hello.member = Some("Hello".into());
        this.send(hello)?;
        Ok(this)
    }

    fn send(&mut self, mut message: Message) -> Result<(), Error> {
        self.serial = self.serial.checked_add(1).unwrap_or(1);
        message.serial = self.serial;
        self.bus.write(&message.write()).map_err(gone)
    }

    /// Sends what `open` returns for the number of the window.
    pub fn show(&mut self, open: impl FnOnce(u64) -> Message) -> Result<(), Error> {
        let number = self.serial.checked_add(1).unwrap_or(1);
        self.send(open(number.into()))?;
        self.asked = Some(number);
        Ok(())
    }

    /// Closes the window if there is one.
    pub fn close(&mut self) -> Result<(), Error> {
        match self.asked.take() {
            Some(number) => self.send(desktop::close(self.name, number.into())),
            None => Ok(()),
        }
    }

    /// What the desktop said about the window, if it did. Then that is closed.
    pub fn answer(&mut self) -> Result<Option<Message>, Error> {
        while let (bytes, count @ 1..) = self.bus.read().map_err(gone)? {
            self.incoming.extend_from_slice(&bytes[..count]);
        }
        if !self.is_known {
            let end = self.incoming.windows(2).position(|two| two == b"\r\n");
            let Some(end) = end else {
                return Ok(None);
            };
            self.incoming.drain(..end + 2);
            self.is_known = true;
        }
        while let Some(length) = wire::length(&self.incoming).map_err(garbled)? {
            if self.incoming.len() < length {
                break;
            }
            let rest = self.incoming.split_off(length);
            let message = Message::read(&self.incoming).map_err(garbled)?;
            self.incoming = rest;
            // The bus only lets the one who was asked answer.
            if message.reply_to.is_some() && message.reply_to == self.asked {
                self.asked = None;
                return Ok(Some(message));
            }
        }
        Ok(None)
    }
}
