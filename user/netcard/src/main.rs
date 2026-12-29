//! The driver for the network card of a virtual machine. It moves packets between the
//! card and memory that it shares with the network service, and never looks inside.
//!
//! Since the card writes to memory by itself, this driver could make it write
//! anywhere. It's as trusted as the kernel, so whatever the internet sends is read
//! by another program.

#![no_std]
#![no_main]

use abi::{Error, FRAME_SIZE, kind, rights};
use core::num::NonZeroU32;
use rt::{
    Event, Extra, Message, Notification, Received,
    netcard::{
        BUFFER, CRASH, FRAMES, INFO, MAX_PACKET, OK, PACKETS, PRESENT, RECEIVE, REFUSED, ROOM,
        SEND, WATCH, arrived,
    },
    object::{acknowledge, bind, copy, delete, make},
    reply_with,
    service::{self, CALLS, EXTRAS},
    start,
};
use virtio::{Device, LOCATION, Location, Part, Problem, RING_ROOM, Ring, map_for_device, slots};

rt::entry!(main);

/// What init's service list grants.
const REGISTERS: u64 = EXTRAS;
const INTERRUPT: u64 = EXTRAS + 1;
const DMA: u64 = EXTRAS + 2;
const SPACE: u64 = EXTRAS + 3;
const MEMORY: u64 = EXTRAS + 4;

/// Nothing else here uses addresses like these.
const REGISTERS_START: u64 = 0x10_0000_0000;
const ARRIVING_PAGE: u64 = 0x10_0010_0000;
const LEAVING_PAGE: u64 = 0x10_0010_1000;
const PACKETS_START: u64 = 0x10_0010_2000;

/// The card says what its address is.
const HAS_ADDRESS: u64 = 1 << 5;

const ARRIVING: u16 = 0;
const LEAVING: u16 = 1;

/// Comes before every packet. It asks for nothing special, so it's all zeros.
const HEADER: usize = 12;
const _: () = assert!(RING_ROOM + PACKETS * HEADER <= FRAME_SIZE as usize);
const _: () = assert!(PACKETS == slots(2));

/// How often to look for packets if there is no interrupt, in milliseconds. Otherwise
/// only in case one got lost.
const LOOK_EVERY: NonZeroU32 = NonZeroU32::new(10).unwrap();
const LOOK_ANYWAY_EVERY: NonZeroU32 = NonZeroU32::new(1000).unwrap();

struct Card {
    device: Device,
    arriving: Ring<2>,
    leaving: Ring<2>,
    address: u64,
    /// The shared frames: handles and physical addresses.
    frames: [(u64, u64); 2 * FRAMES as usize],
    /// Packets that the network service has, as bits.
    lent: u32,
    /// Who wants to know about packets.
    watcher: Option<Notification>,
    crashes: bool,
}

fn main(argument: usize) -> u64 {
    let Err(error) = run(argument == 1);
    match error {
        Problem::Unsupported => 1,
        Problem::Kernel(error) => 2 + error as u64,
    }
}

fn run(crashes: bool) -> Result<core::convert::Infallible, Problem> {
    let mut card = match start::variable(LOCATION).and_then(Location::parse) {
        Some(location) => Some(Card::set_up(location, crashes)?),
        None => None,
    };
    let interrupts = Notification(make(MEMORY, kind::NOTIFICATION)?);
    let mut limit = LOOK_EVERY;
    // Without a line, this is a capability for nothing.
    if card.is_some() && bind(INTERRUPT, copy(interrupts.0, rights::SEND, 1)?).is_ok() {
        limit = LOOK_ANYWAY_EVERY;
    }
    service::ready()?;
    loop {
        let limit = card.is_some().then_some(limit);
        match CALLS.recv_or_wait(true, interrupts, limit) {
            Ok(Event::Call(request)) => {
                let (message, send) = answer(&mut card, request)?;
                // The caller may be gone.
                let _ = reply_with(
                    message,
                    Extra {
                        send,
                        accept: false,
                    },
                );
            }
            Ok(Event::Bits(_)) => {
                if let Some(card) = &card {
                    card.device.take_interrupt();
                    acknowledge(INTERRUPT)?;
                    card.tell();
                }
            }
            Err(Error::TimedOut) => {
                if let Some(card) = &card {
                    card.tell();
                }
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn answer(
    card: &mut Option<Card>,
    request: Received,
) -> Result<(Message, Option<(u64, u8)>), Problem> {
    let [a, b, ..] = request.message.words;
    let reply = |words| Message { label: OK, words };
    let refused = Message {
        label: REFUSED,
        ..Message::default()
    };
    Ok(match (request.message.label, card, request.capability) {
        (INFO, card, None) => {
            let info = card.as_ref().map_or(0, |card| PRESENT | card.address);
            (reply([info, 0, 0, 0]), None)
        }
        (BUFFER, Some(card), None) if a < 2 * FRAMES => {
            let (frame, _) = card.frames[a as usize];
            (reply([0; 4]), Some((frame, rights::READ | rights::WRITE)))
        }
        (WATCH, Some(card), Some(handle)) => {
            if let Some(old) = card.watcher.replace(Notification(handle)) {
                delete(old.0)?;
            }
            card.tell();
            (reply([0; 4]), None)
        }
        (RECEIVE, Some(card), None) => (reply(card.receive(a as u32, b)), None),
        (SEND, Some(card), None) => {
            if card.can_send(a, b) {
                card.send(a as usize, b as u32);
                (reply([0; 4]), None)
            } else {
                (refused, None)
            }
        }
        (_, _, capability) => {
            if let Some(handle) = capability {
                delete(handle)?;
            }
            (refused, None)
        }
    })
}

impl Card {
    fn set_up(location: Location, crashes: bool) -> Result<Self, Problem> {
        // SAFETY: nothing else uses these addresses. Init resets the device before this
        // program starts, and before it frees the memory.
        let (device, arriving, leaving) = unsafe {
            let device = Device::map(REGISTERS, SPACE, MEMORY, REGISTERS_START, location)?;
            if device.negotiate(HAS_ADDRESS)? & HAS_ADDRESS == 0 {
                return Err(Problem::Unsupported);
            }
            let arriving = device.ring(ARRIVING, true, SPACE, MEMORY, DMA, ARRIVING_PAGE)?;
            let leaving = device.ring(LEAVING, false, SPACE, MEMORY, DMA, LEAVING_PAGE)?;
            (device, arriving, leaving)
        };
        let mut frames = [(0, 0); 2 * FRAMES as usize];
        for (i, frame) in (0..).zip(&mut frames) {
            // SAFETY: as above.
            let (physical, handle) =
                unsafe { map_for_device(SPACE, MEMORY, DMA, PACKETS_START + i * FRAME_SIZE) }?;
            *frame = (handle, physical);
        }
        let low = u64::from(device.read_own(0));
        let high = u64::from(device.read_own(4)) & 0xffff;
        let mut card = Self {
            device,
            arriving,
            leaving,
            address: high << 32 | low,
            frames,
            lent: 0,
            watcher: None,
            crashes,
        };
        for number in 0..PACKETS {
            card.expect(number);
        }
        card.device.start();
        card.arriving.notify();
        Ok(card)
    }

    /// Where a packet is. Those to send come after those that arrive.
    fn physical(&self, place: usize) -> u64 {
        let place = place * ROOM;
        let (_, frame) = self.frames[place / FRAME_SIZE as usize];
        frame + place as u64 % FRAME_SIZE
    }

    /// Lets the card fill a packet.
    fn expect(&mut self, number: usize) {
        let header = Part {
            address: self.arriving.physical(RING_ROOM + number * HEADER),
            length: HEADER as u32,
            device_writes: true,
        };
        let data = Part {
            address: self.physical(number),
            length: ROOM as u32,
            device_writes: true,
        };
        // SAFETY: the header is in the ring's page, and the data in frames from
        // `map_for_device`.
        unsafe { self.arriving.send(number, [header, data]) };
    }

    fn tell(&self) {
        if let Some(watcher) = self.watcher {
            // It may be gone. Then the next one watches soon.
            let _ = watcher.notify();
        }
    }

    fn receive(&mut self, finished: u32, wanted: u64) -> [u64; 4] {
        let mut left = finished & self.lent;
        if left != 0 {
            self.lent &= !left;
            while left != 0 {
                self.expect(left.trailing_zeros() as usize);
                left &= left - 1;
            }
            self.arriving.notify();
        }
        while self.leaving.take_done().is_some() {}
        let mut words = [0, 0, 0, u64::from(self.leaving.busy())];
        for word in &mut words[..wanted.min(3) as usize] {
            let Some((number, written)) = self.arriving.take_done() else {
                break;
            };
            self.lent |= 1 << number;
            *word = arrived(number, written.saturating_sub(HEADER).min(ROOM));
        }
        words
    }

    fn can_send(&mut self, number: u64, length: u64) -> bool {
        while self.leaving.take_done().is_some() {}
        number < PACKETS as u64
            && self.leaving.busy() & 1 << number == 0
            && (1..=MAX_PACKET as u64).contains(&length)
    }

    fn send(&mut self, number: usize, length: u32) {
        if self.crashes && self.ends_with_crash(number, length as usize) {
            rt::exit(666);
        }
        let header = Part {
            address: self.leaving.physical(RING_ROOM + number * HEADER),
            length: HEADER as u32,
            device_writes: false,
        };
        let data = Part {
            address: self.physical(PACKETS + number),
            length,
            device_writes: false,
        };
        // SAFETY: as in `expect`.
        unsafe { self.leaving.send(number, [header, data]) };
        self.leaving.notify();
    }

    fn ends_with_crash(&self, number: usize, length: usize) -> bool {
        let Some(start) = length.checked_sub(CRASH.len()) else {
            return false;
        };
        let place = PACKETS_START + ((PACKETS + number) * ROOM + start) as u64;
        // SAFETY: it's mapped and inside the packet, and bytes can have any value.
        unsafe { (place as *const [u8; CRASH.len()]).read_volatile() == *CRASH }
    }
}
