//! The driver for the network card of a virtual machine. It moves packets between the
//! card and memory that the network service shares, and never looks inside. It calls that
//! service, which goes on if this driver crashes.
//!
//! Since the card writes to memory by itself, this driver could make it write
//! anywhere. It's as trusted as the kernel, so whatever the internet sends is read
//! by another program.

#![no_std]
#![no_main]

use abi::{Error, FRAME_SIZE, kind, rights};
use core::num::NonZeroU32;
use rt::{
    Endpoint, Event, Extra, Message, Notification,
    netcard::{
        CONNECT, CRASH, EXCHANGE, FRAME, FRAMES, MAX_PACKET, OK, PACKETS, PRESENT, ROOM, describe,
        parse,
    },
    object::{acknowledge, bind, copy, delete, make},
    reply,
    service::{self, CALLS, EXTRAS},
    start,
};
use virtio::{
    Device, LOCATION, Location, Part, Problem, RING_ROOM, Ring, share_with_device, slots,
};

rt::entry!(main);

/// What init's service list grants.
const REGISTERS: u64 = EXTRAS;
const INTERRUPT: u64 = EXTRAS + 1;
const DMA: u64 = EXTRAS + 2;
const SPACE: u64 = EXTRAS + 3;
const MEMORY: u64 = EXTRAS + 4;
/// The network service.
const NET: Endpoint = Endpoint(EXTRAS + 5);

/// Bits of the notification.
const CARD_BIT: u64 = 1;
const SERVICE_BIT: u64 = 2;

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
    /// The physical addresses of the shared frames.
    frames: [u64; 2 * FRAMES as usize],
    /// Packets that the network service has, as bits.
    lent: u32,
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
    // Also without a card. While they are mapped here, this program ends with the service,
    // so the next one hears of the card too.
    let frames = take_frames()?;
    let mut card = match start::variable(LOCATION).and_then(Location::parse) {
        Some(location) => Some(Card::set_up(location, frames, crashes)?),
        None => None,
    };
    let news = Notification(make(MEMORY, kind::NOTIFICATION)?);
    let mut limit = LOOK_EVERY;
    // Without a line, this is a capability for nothing.
    if card.is_some() && bind(INTERRUPT, copy(news.0, rights::SEND, CARD_BIT)?).is_ok() {
        limit = LOOK_ANYWAY_EVERY;
    }
    match &card {
        Some(card) => {
            let send = rights::SEND;
            let wake = copy(news.0, send | rights::GRANT, SERVICE_BIT)?;
            tell_service(
                CONNECT,
                [PRESENT | card.address, 0, 0, 0],
                Some((wake, send)),
            )?;
            delete(wake)?;
        }
        None => {
            tell_service(CONNECT, [0; 4], None)?;
        }
    }
    service::ready()?;
    loop {
        let limit = card.is_some().then_some(limit);
        let event = CALLS.recv_or_wait(true, news, limit);
        let bits = match event {
            Ok(Event::Bits(bits)) => bits,
            Err(Error::TimedOut) => 0,
            Ok(Event::Call(request)) => {
                // Only init has something to say, and `CALLS` answers that.
                if let Some(handle) = request.capability {
                    delete(handle)?;
                }
                // The caller may be gone.
                let _ = reply(Message {
                    label: rt::netcard::REFUSED,
                    ..Message::default()
                });
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        if let Some(card) = &mut card {
            if bits & CARD_BIT != 0 {
                card.device.take_interrupt();
                acknowledge(INTERRUPT)?;
            }
            card.exchange(bits & SERVICE_BIT != 0)?;
        }
    }
}

/// Calls the network service. It only refuses or is gone if something is very wrong. Then
/// init starts this driver again.
fn tell_service(label: u64, words: [u64; 4], send: Option<(u64, u8)>) -> Result<[u64; 4], Error> {
    let accept = false;
    let answer = NET.call_with(Message { label, words }, Extra { send, accept })?;
    match answer.message.label {
        OK => Ok(answer.message.words),
        _ => Err(Error::BadArgument),
    }
}

/// Maps the frames that the service shares, and returns their physical addresses.
fn take_frames() -> Result<[u64; 2 * FRAMES as usize], Error> {
    let mut frames = [0; 2 * FRAMES as usize];
    for (i, physical) in (0..).zip(&mut frames) {
        let request = Message {
            label: FRAME,
            words: [i, 0, 0, 0],
        };
        let extra = Extra {
            send: None,
            accept: true,
        };
        let answer = NET.call_with(request, extra)?;
        let frame = answer.capability.ok_or(Error::BadHandle)?;
        let address = PACKETS_START + i * FRAME_SIZE;
        // SAFETY: nothing else uses these addresses, and nothing unmaps them. Init resets
        // the device before it frees this program's memory.
        *physical = unsafe { share_with_device(SPACE, MEMORY, DMA, frame, address) }?;
        delete(frame)?;
    }
    Ok(frames)
}

impl Card {
    fn set_up(
        location: Location,
        frames: [u64; 2 * FRAMES as usize],
        crashes: bool,
    ) -> Result<Self, Problem> {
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
        let low = u64::from(device.read_own(0));
        let high = u64::from(device.read_own(4)) & 0xffff;
        let mut card = Self {
            device,
            arriving,
            leaving,
            address: high << 32 | low,
            frames,
            lent: 0,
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
        self.frames[place / FRAME_SIZE as usize] + place as u64 % FRAME_SIZE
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
        // `share_with_device`.
        unsafe { self.arriving.send(number, [header, data]) };
    }

    /// Passes packets on in both directions until there are no more. Without any that
    /// arrived, it only calls the service if that `is_wanted`.
    fn exchange(&mut self, mut is_wanted: bool) -> Result<(), Error> {
        loop {
            let mut words = [0; 4];
            let mut is_full = true;
            for word in &mut words[..3] {
                let Some((number, written)) = self.arriving.take_done() else {
                    is_full = false;
                    break;
                };
                self.lent |= 1 << number;
                *word = describe(number, written.saturating_sub(HEADER).min(ROOM));
            }
            if words == [0; 4] && !is_wanted {
                return Ok(());
            }
            while self.leaving.take_done().is_some() {}
            words[3] = self.leaving.busy().into();
            let [a, b, c, finished] = tell_service(EXCHANGE, words, None)?;
            self.take_back(finished as u32);
            for (number, length) in [a, b, c].into_iter().filter_map(parse) {
                self.send(number, length)?;
            }
            if a != 0 {
                self.leaving.notify();
            }
            // There may be more than fits into one call.
            is_wanted = is_full || c != 0;
        }
    }

    /// Lets the card use packets again that the service is done with.
    fn take_back(&mut self, finished: u32) {
        let mut left = finished & self.lent;
        if left != 0 {
            self.lent &= !left;
            while left != 0 {
                self.expect(left.trailing_zeros() as usize);
                left &= left - 1;
            }
            self.arriving.notify();
        }
    }

    fn send(&mut self, number: usize, length: usize) -> Result<(), Error> {
        if self.leaving.busy() & 1 << number != 0 || !(1..=MAX_PACKET).contains(&length) {
            return Err(Error::BadArgument);
        }
        if self.crashes && self.ends_with_crash(number, length) {
            rt::exit(666);
        }
        let header = Part {
            address: self.leaving.physical(RING_ROOM + number * HEADER),
            length: HEADER as u32,
            device_writes: false,
        };
        let data = Part {
            address: self.physical(PACKETS + number),
            length: length as u32,
            device_writes: false,
        };
        // SAFETY: as in `expect`.
        unsafe { self.leaving.send(number, [header, data]) };
        Ok(())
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
