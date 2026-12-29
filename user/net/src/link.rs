//! Connects smoltcp to the driver of the network card.

use rt::netcard::{Card, MAX_PACKET, ROOM};
use smoltcp::{
    phy::{self, Device, DeviceCapabilities, Medium},
    time::Instant,
};

pub struct Link {
    /// Nothing if there is no card, or the driver is gone. Then init soon restarts
    /// this service too.
    card: Option<Card>,
    /// A copy of the packet that just arrived, because the card could still write to
    /// the shared one.
    packet: [u8; ROOM],
    /// Whether something couldn't be sent yet.
    is_full: bool,
}

impl Link {
    pub fn new(card: Option<Card>) -> Self {
        Self {
            card,
            packet: [0; ROOM],
            is_full: false,
        }
    }

    pub fn address(&self) -> Option<[u8; 6]> {
        self.card.as_ref().map(|card| card.address)
    }

    /// Whether the last packets had no room. Asking changes that.
    pub fn was_full(&mut self) -> bool {
        core::mem::take(&mut self.is_full)
    }

    /// Whether there is a card with room for one more packet.
    fn can_send(&mut self) -> bool {
        match self.card.as_mut().map(Card::can_send) {
            Some(Ok(can_send)) => {
                self.is_full |= !can_send;
                can_send
            }
            Some(Err(_)) => {
                self.card = None;
                false
            }
            None => false,
        }
    }
}

impl Device for Link {
    type RxToken<'a> = Incoming<'a>;
    type TxToken<'a> = Outgoing<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Incoming<'_>, Outgoing<'_>)> {
        // There must be room for an answer.
        if !self.can_send() {
            return None;
        }
        let card = self.card.as_mut()?;
        let Ok(arrived) = card.receive() else {
            self.card = None;
            return None;
        };
        let length = card.read(arrived?, |packet| {
            self.packet[..packet.len()].copy_from_slice(packet);
            packet.len()
        });
        Some((Incoming(&self.packet[..length]), Outgoing(&mut self.card)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Outgoing<'_>> {
        self.can_send().then_some(Outgoing(&mut self.card))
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
pub struct Outgoing<'a>(&'a mut Option<Card>);

impl phy::TxToken for Outgoing<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
        let card = self.0.as_mut().expect("there is one");
        let mut result = None;
        let sent = card.send(length, |packet| result = Some(f(packet)));
        if sent.is_err() {
            *self.0 = None;
        }
        result.expect("the card always asks for the packet first")
    }
}
