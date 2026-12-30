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
        ALL_FRAMES, CONNECT, CRASH, EXCHANGE, FRAME, Lists, MAX_PACKET, OK, PACKETS, PLACE,
        PRESENT, ROOM, START, from_words, to_words,
    },
    object::{acknowledge, bind, copy, delete, make},
    reply,
    service::{self, CALLS, EXTRAS},
    start,
};
use virtio::{Device, LOCATION, Location, Part, Problem, Ring, share_with_device};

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

/// Comes right before every packet. It asks for nothing special, so it's all zeros.
const HEADER: usize = 12;
const _: () = assert!(HEADER <= START);

/// How often to look for packets if there is no interrupt, in milliseconds. Otherwise
/// only in case one got lost.
const LOOK_EVERY: NonZeroU32 = NonZeroU32::new(10).unwrap();
const LOOK_ANYWAY_EVERY: NonZeroU32 = NonZeroU32::new(1000).unwrap();

struct Card {
    device: Device,
    /// The header and the packet are one part.
    arriving: Ring<1, PACKETS>,
    leaving: Ring<1, PACKETS>,
    address: u64,
    /// The physical addresses of the shared frames.
    frames: [u64; ALL_FRAMES],
    lists: Lists,
    /// Packets that the network service has, as bits.
    lent: u128,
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
fn take_frames() -> Result<[u64; ALL_FRAMES], Error> {
    let mut frames = [0; ALL_FRAMES];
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
        frames: [u64; ALL_FRAMES],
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
            // SAFETY: `take_frames` mapped them there, and they stay.
            lists: unsafe { Lists::new(PACKETS_START) },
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

    /// A packet with its header. Those to send come after those that arrive.
    fn part(&self, place: usize, length: usize, device_writes: bool) -> Part {
        let place = place * PLACE + START - HEADER;
        Part {
            address: self.frames[place / FRAME_SIZE as usize] + place as u64 % FRAME_SIZE,
            length: (HEADER + length) as u32,
            device_writes,
        }
    }

    /// Lets the card fill a packet.
    fn expect(&mut self, number: usize) {
        let part = self.part(number, ROOM, true);
        // SAFETY: it's in frames from `share_with_device`.
        unsafe { self.arriving.send(number, [part]) };
    }

    /// Passes packets on in both directions until there are no more. Without any that
    /// arrived, it only calls the service if that `is_wanted`.
    fn exchange(&mut self, mut is_wanted: bool) -> Result<(), Error> {
        // It looks by itself until there is nothing left.
        self.arriving.set_interrupts(false);
        loop {
            let mut arrived = 0;
            // Each packet can only come once, so they fit.
            while let Some((number, written)) = self.arriving.take_done() {
                self.lent |= 1 << number;
                let length = written.saturating_sub(HEADER).min(ROOM);
                self.lists.put(false, arrived, number, length);
                arrived += 1;
            }
            if arrived == 0 && !is_wanted {
                self.arriving.set_interrupts(true);
                if !self.arriving.has_done() {
                    return Ok(());
                }
                self.arriving.set_interrupts(false);
                continue;
            }
            is_wanted = false;
            while self.leaving.take_done().is_some() {}
            let [low, high] = to_words(self.leaving.busy());
            let words = [arrived as u64, low, high, 0];
            let [count, low, high, _] = tell_service(EXCHANGE, words, None)?;
            self.take_back(from_words([low, high]));
            for i in 0..(count as usize).min(PACKETS) {
                let (number, length) = self.lists.get(true, i).ok_or(Error::BadArgument)?;
                self.send(number, length)?;
            }
            if count != 0 {
                self.leaving.notify();
            }
        }
    }

    /// Lets the card use packets again that the service is done with.
    fn take_back(&mut self, finished: u128) {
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
        let part = self.part(PACKETS + number, length, false);
        // SAFETY: as in `expect`. The service leaves the header as it was, all zeros.
        unsafe { self.leaving.send(number, [part]) };
        Ok(())
    }

    fn ends_with_crash(&self, number: usize, length: usize) -> bool {
        let Some(start) = length.checked_sub(CRASH.len()) else {
            return false;
        };
        let place = PACKETS_START + ((PACKETS + number) * PLACE + START + start) as u64;
        // SAFETY: it's mapped and inside the packet, and bytes can have any value.
        unsafe { (place as *const [u8; CRASH.len()]).read_volatile() == *CRASH }
    }
}
