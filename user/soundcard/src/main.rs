//! The driver for the sound card of a virtual machine. It passes sound from memory that
//! it shares with the sound service on to the card.
//!
//! The card can also record. This driver never asks it to, so nobody can listen.
//!
//! Since the card uses memory by itself, this driver is as trusted as the kernel.

#![no_std]
#![no_main]

use abi::{Error, FRAME_SIZE, kind, rights};
use core::num::NonZeroU32;
use rt::{
    Event, Extra, Log, Message, Notification, Received, clock,
    object::{acknowledge, bind, copy, delete, make},
    reply_with,
    service::{self, CALLS, EXTRAS},
    sleep,
    soundcard::{
        BUFFER, FRAMES, INFO, OK, PERIOD_SIZE, PERIODS, PLAY, REFUSED, REST, ROOM, STATE, WATCH,
    },
    start,
};
use virtio::{
    Device, LOCATION, Location, Part, Problem, QUEUE_ROOM, Queue, RING_ROOM, Ring, map_for_device,
};

rt::entry!(main);

/// What init's service list grants.
const REGISTERS: u64 = EXTRAS;
const INTERRUPT: u64 = EXTRAS + 1;
const DMA: u64 = EXTRAS + 2;
const SPACE: u64 = EXTRAS + 3;
const MEMORY: u64 = EXTRAS + 4;
const LOG: Log = Log(EXTRAS + 5);

/// Nothing else here uses addresses like these.
const REGISTERS_START: u64 = 0x10_0000_0000;
const CONTROL_PAGE: u64 = 0x10_0010_0000;
const PLAYING_PAGE: u64 = 0x10_0010_1000;
const PERIODS_START: u64 = 0x10_0010_2000;

/// The numbers of the queues.
const CONTROL: u16 = 0;
const PLAYING: u16 = 2;

/// What to ask the card for, and what it answers.
mod request {
    pub const INFO: u32 = 0x100;
    pub const SETTINGS: u32 = 0x101;
    pub const PREPARE: u32 = 0x102;
    pub const START: u32 = 0x104;
    pub const STOP: u32 = 0x105;
    pub const DONE: u32 = 0x8000;
}

/// Bits of the formats and rates, and the numbers of those bits.
const SIGNED_16_BITS: u8 = 5;
const RATE_48000: u8 = 7;
/// Whether a stream of the card plays or records.
const PLAYS: u8 = 0;

/// Where the answer to a request is in the queue's page.
const ANSWER: usize = QUEUE_ROOM + 64;
/// The largest answer: a status, and what a stream can do.
const ANSWER_SIZE: usize = 4 + INFO_SIZE;
const INFO_SIZE: usize = 32;

/// Comes before each period, and what the card writes after it.
const HEADER: usize = 4;
const STATUS: usize = 8;
const _: () = assert!(RING_ROOM + PERIODS * (HEADER + STATUS) <= FRAME_SIZE as usize);

/// How long the card can take to answer, in milliseconds.
const PATIENCE: u64 = 1000;
/// How often to look for played periods if there is no interrupt, in milliseconds.
/// Otherwise only in case one got lost.
const LOOK_EVERY: NonZeroU32 = NonZeroU32::new(5).unwrap();
const LOOK_ANYWAY_EVERY: NonZeroU32 = NonZeroU32::new(100).unwrap();

struct Card {
    device: Device,
    control: Queue,
    playing: Ring<3>,
    /// The number of the stream that plays.
    stream: u32,
    is_on: bool,
    /// The shared frames: handles and physical addresses.
    frames: [(u64, u64); FRAMES as usize],
    /// Who wants to know about played periods.
    watcher: Option<Notification>,
}

fn main(_: usize) -> u64 {
    let Err(error) = run();
    match error {
        Problem::Unsupported => 1,
        Problem::Kernel(error) => 2 + error as u64,
    }
}

fn run() -> Result<core::convert::Infallible, Problem> {
    let mut card = match start::variable(LOCATION).and_then(Location::parse) {
        Some(location) => match Card::set_up(location) {
            Ok(card) => Some(card),
            // The rest of the system works without sound.
            Err(Problem::Unsupported) => {
                let _ = LOG.line(format_args!("soundcard: this card can't play what we need"));
                None
            }
            Err(error) => return Err(error),
        },
        None => None,
    };
    let interrupts = Notification(make(MEMORY, kind::NOTIFICATION)?);
    let mut look_every = LOOK_EVERY;
    // Without a line, this is a capability for nothing.
    if card.is_some() && bind(INTERRUPT, copy(interrupts.0, rights::SEND, 1)?).is_ok() {
        look_every = LOOK_ANYWAY_EVERY;
    }
    service::ready()?;
    loop {
        let is_playing = card.as_ref().is_some_and(|card| card.playing.busy() != 0);
        let limit = is_playing.then_some(look_every);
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
                if let Some(card) = &mut card {
                    card.device.take_interrupt();
                    acknowledge(INTERRUPT)?;
                    card.take_played();
                }
            }
            Err(Error::TimedOut) => {
                if let Some(card) = &mut card {
                    card.take_played();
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
    let word = request.message.words[0];
    let reply = |word| Message {
        label: OK,
        words: [word, 0, 0, 0],
    };
    let refused = Message {
        label: REFUSED,
        ..Message::default()
    };
    Ok(match (request.message.label, card, request.capability) {
        (INFO, card, None) => (reply(card.is_some().into()), None),
        (BUFFER, Some(card), None) if word < FRAMES => {
            let (frame, _) = card.frames[word as usize];
            (reply(0), Some((frame, rights::READ | rights::WRITE)))
        }
        (WATCH, Some(card), Some(handle)) => {
            if let Some(old) = card.watcher.replace(Notification(handle)) {
                delete(old.0)?;
            }
            (reply(0), None)
        }
        (PLAY, Some(card), None)
            if word < PERIODS as u64 && card.playing.busy() & 1 << word == 0 =>
        {
            card.play(word as usize)?;
            (reply(card.playing.busy().into()), None)
        }
        (STATE, Some(card), None) => {
            card.take_played();
            (reply(card.playing.busy().into()), None)
        }
        (REST, Some(card), None) if card.playing.busy() == 0 => {
            if card.is_on {
                card.ask(&[request::STOP, card.stream])?;
                card.is_on = false;
            }
            (reply(0), None)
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
    fn set_up(location: Location) -> Result<Self, Problem> {
        // SAFETY: nothing else uses these addresses. Init resets the device before this
        // program starts, and before it frees the memory.
        let (device, control, playing) = unsafe {
            let device = Device::map(REGISTERS, SPACE, MEMORY, REGISTERS_START, location)?;
            device.negotiate(0)?;
            let control = device.queue(CONTROL, SPACE, MEMORY, DMA, CONTROL_PAGE)?;
            let playing = device.ring(PLAYING, true, SPACE, MEMORY, DMA, PLAYING_PAGE)?;
            (device, control, playing)
        };
        let mut frames = [(0, 0); FRAMES as usize];
        for (i, frame) in (0..).zip(&mut frames) {
            // SAFETY: as above.
            let (physical, handle) =
                unsafe { map_for_device(SPACE, MEMORY, DMA, PERIODS_START + i * FRAME_SIZE) }?;
            *frame = (handle, physical);
        }
        device.start();
        let streams = device.read_own(4);
        let mut card = Self {
            device,
            control,
            playing,
            stream: 0,
            is_on: false,
            frames,
            watcher: None,
        };
        card.stream = card.find_stream(streams)?.ok_or(Problem::Unsupported)?;
        let size = PERIOD_SIZE as u32;
        let settings = u32::from_le_bytes([2, SIGNED_16_BITS, RATE_48000, 0]);
        let all = size * PERIODS as u32;
        card.ask(&[request::SETTINGS, card.stream, all, size, 0, settings])?;
        card.ask(&[request::PREPARE, card.stream])?;
        Ok(card)
    }

    /// Looks for a stream that plays what the sound service makes.
    fn find_stream(&mut self, streams: u32) -> Result<Option<u32>, Problem> {
        // There are never many.
        for stream in 0..streams.min(16) {
            self.ask(&[request::INFO, stream, 1, INFO_SIZE as u32])?;
            let byte = |at| self.control.get_byte(ANSWER + 4 + at);
            let long = |at| u64::from_le_bytes(core::array::from_fn(|i| byte(at + i)));
            let (formats, rates) = (long(8), long(16));
            let [direction, fewest, most] = [24, 25, 26].map(byte);
            if direction == PLAYS
                && formats & 1 << SIGNED_16_BITS != 0
                && rates & 1 << RATE_48000 != 0
                && (fewest..=most).contains(&2)
            {
                return Ok(Some(stream));
            }
        }
        Ok(None)
    }

    /// Sends a request, and waits until it's done.
    fn ask(&mut self, words: &[u32]) -> Result<(), Problem> {
        let bytes = words.iter().flat_map(|word| word.to_le_bytes());
        for (i, byte) in bytes.enumerate() {
            self.control.put_byte(QUEUE_ROOM + i, byte);
        }
        for i in 0..4 {
            self.control.put_byte(ANSWER + i, 0);
        }
        let has_info = words[0] == request::INFO;
        let parts = [
            Part {
                address: self.control.physical(QUEUE_ROOM),
                length: size_of_val(words) as u32,
                device_writes: false,
            },
            Part {
                address: self.control.physical(ANSWER),
                length: if has_info { ANSWER_SIZE as u32 } else { 4 },
                device_writes: true,
            },
        ];
        // SAFETY: both are in the driver's part of the queue's page.
        unsafe { self.control.send(&parts) };
        let end = clock() + PATIENCE;
        while !self.control.is_done() {
            if clock() > end {
                return Err(Problem::Unsupported);
            }
            sleep(1);
        }
        let status = core::array::from_fn(|i| self.control.get_byte(ANSWER + i));
        match u32::from_le_bytes(status) {
            request::DONE => Ok(()),
            _ => Err(Problem::Unsupported),
        }
    }

    fn play(&mut self, number: usize) -> Result<(), Problem> {
        let place = RING_ROOM + number * (HEADER + STATUS);
        self.playing.put_word(place, self.stream);
        let (_, frame) = self.frames[number * ROOM / FRAME_SIZE as usize];
        let parts = [
            Part {
                address: self.playing.physical(place),
                length: HEADER as u32,
                device_writes: false,
            },
            Part {
                address: frame + (number * ROOM) as u64 % FRAME_SIZE,
                length: PERIOD_SIZE as u32,
                device_writes: false,
            },
            Part {
                address: self.playing.physical(place + HEADER),
                length: STATUS as u32,
                device_writes: true,
            },
        ];
        // SAFETY: the data is in frames from `map_for_device`, and the rest in the
        // ring's page.
        unsafe { self.playing.send(number, parts) };
        self.playing.notify();
        if !self.is_on {
            self.ask(&[request::START, self.stream])?;
            self.is_on = true;
        }
        Ok(())
    }

    /// Takes back the periods that were played, and says so.
    fn take_played(&mut self) {
        let mut any = false;
        while self.playing.take_done().is_some() {
            any = true;
        }
        if any && let Some(watcher) = self.watcher {
            // It may be gone. Then the next one watches soon.
            let _ = watcher.notify();
        }
    }
}
