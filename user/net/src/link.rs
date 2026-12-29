//! Connects smoltcp to the driver of the network card.

use rt::netcard::{Card, MAX_PACKET, ROOM};
use smoltcp::{
    phy::{self, Device, DeviceCapabilities, Medium},
    time::Instant,
};

pub struct Link {
    pub card: Card,
    /// A copy of the packet that just arrived, because the card could still write to
    /// the shared one.
    packet: [u8; ROOM],
}

impl Link {
    pub fn new(card: Card) -> Self {
        Self {
            card,
            packet: [0; ROOM],
        }
    }
}

impl Device for Link {
    type RxToken<'a> = Incoming<'a>;
    type TxToken<'a> = Outgoing<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Incoming<'_>, Outgoing<'_>)> {
        // There must be room for an answer.
        if !self.card.can_send() {
            return None;
        }
        let arrived = self.card.receive()?;
        let length = self.card.read(arrived, |packet| {
            self.packet[..packet.len()].copy_from_slice(packet);
            packet.len()
        });
        Some((Incoming(&self.packet[..length]), Outgoing(&mut self.card)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Outgoing<'_>> {
        self.card.can_send().then_some(Outgoing(&mut self.card))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.medium = Medium::Ethernet;
        capabilities.max_transmission_unit = MAX_PACKET;
        capabilities
    }
}

pub struct Incoming<'a>(&'a [u8]);

impl phy::RxToken for Incoming<'_> {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(self.0)
    }
}

/// Only exists while the card has room.
pub struct Outgoing<'a>(&'a mut Card);

impl phy::TxToken for Outgoing<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
        self.0.send(length, f)
    }
}
