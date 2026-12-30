//! The driver for the sound card of a virtual machine. It passes sound from memory that
//! the sound service shares on to the card. It calls that service, which goes on if this
//! driver crashes.
//!
//! The card can also record. This driver never asks it to, so nobody can listen.
//!
//! Since the card uses memory by itself, this driver is as trusted as the kernel.

#![no_std]
#![no_main]

use abi::{Error, FRAME_SIZE, kind, rights};
use core::num::NonZeroU32;
use rt::{
    Endpoint, Event, Extra, Log, Message, Notification, clock,
    object::{acknowledge, bind, copy, delete, make},
    reply,
    service::{self, CALLS, EXTRAS},
    sleep,
    soundcard::{
        CONNECT, CRASH_AFTER, FRAME, FRAMES, NEXT, OK, PERIOD_SIZE, PERIODS, REFUSED, ROOM,
    },
    start,
};
use virtio::{
    Device, LOCATION, Location, Part, Problem, QUEUE_ROOM, Queue, RING_ROOM, Ring,
    share_with_device,
};

rt::entry!(main);

/// What init's service list grants.
const REGISTERS: u64 = EXTRAS;
const INTERRUPT: u64 = EXTRAS + 1;
const DMA: u64 = EXTRAS + 2;
const SPACE: u64 = EXTRAS + 3;
const MEMORY: u64 = EXTRAS + 4;
const LOG: Log = Log(EXTRAS + 5);
/// The sound service.
const SOUND: Endpoint = Endpoint(EXTRAS + 6);

/// Bits of the notification.
const CARD_BIT: u64 = 1;
const SERVICE_BIT: u64 = 2;

/// Nothing else here uses addresses like these.
const REGISTERS_START: u64 = 0x10_0000_0000;
const CONTROL_PAGE: u64 = 0x10_0010_0000;
const FIRST_CONTROL_PAGE: u64 = 0x10_0011_0000;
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
    pub const RELEASE: u32 = 0x103;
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

/// The queue for requests.
struct Control(Queue);

struct Card {
    device: Device,
    control: Control,
    playing: Ring<3>,
    /// The number of the stream that plays.
    stream: u32,
    is_on: bool,
    /// The physical addresses of the shared frames.
    frames: [u64; FRAMES as usize],
    /// How many periods it played.
    played: usize,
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
        Some(location) => match Card::set_up(location, frames) {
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
    let news = Notification(make(MEMORY, kind::NOTIFICATION)?);
    let mut look_every = LOOK_EVERY;
    // Without a line, this is a capability for nothing.
    if card.is_some() && bind(INTERRUPT, copy(news.0, rights::SEND, CARD_BIT)?).is_ok() {
        look_every = LOOK_ANYWAY_EVERY;
    }
    if card.is_some() {
        let wake = copy(news.0, rights::SEND | rights::GRANT, SERVICE_BIT)?;
        tell_service(CONNECT, 1, Some((wake, rights::SEND)))?;
        delete(wake)?;
    } else {
        tell_service(CONNECT, 0, None)?;
    }
    service::ready()?;
    loop {
        let is_playing = card.as_ref().is_some_and(|card| card.playing.busy() != 0);
        let limit = is_playing.then_some(look_every);
        let bits = match CALLS.recv_or_wait(true, news, limit) {
            Ok(Event::Bits(bits)) => bits,
            Err(Error::TimedOut) => 0,
            Ok(Event::Call(request)) => {
                // Only init has something to say, and `CALLS` answers that.
                if let Some(handle) = request.capability {
                    delete(handle)?;
                }
                // The caller may be gone.
                let _ = reply(Message {
                    label: REFUSED,
                    ..Message::default()
                });
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        let Some(card) = &mut card else {
            continue;
        };
        if bits & CARD_BIT != 0 {
            card.device.take_interrupt();
            acknowledge(INTERRUPT)?;
        }
        if card.take_played() || bits & SERVICE_BIT != 0 {
            if crashes && card.played >= CRASH_AFTER {
                rt::exit(666);
            }
            card.play_next()?;
        }
    }
}

/// Calls the sound service. It only refuses or is gone if something is very wrong. Then
/// init starts this driver again.
fn tell_service(label: u64, word: u64, send: Option<(u64, u8)>) -> Result<[u64; 4], Error> {
    let request = Message {
        label,
        words: [word, 0, 0, 0],
    };
    let accept = false;
    let answer = SOUND.call_with(request, Extra { send, accept })?;
    match answer.message.label {
        OK => Ok(answer.message.words),
        _ => Err(Error::BadArgument),
    }
}

/// Maps the frames that the service shares, and returns their physical addresses.
fn take_frames() -> Result<[u64; FRAMES as usize], Error> {
    let mut frames = [0; FRAMES as usize];
    for (i, physical) in (0..).zip(&mut frames) {
        let request = Message {
            label: FRAME,
            words: [i, 0, 0, 0],
        };
        let extra = Extra {
            send: None,
            accept: true,
        };
        let answer = SOUND.call_with(request, extra)?;
        let frame = answer.capability.ok_or(Error::BadHandle)?;
        let address = PERIODS_START + i * FRAME_SIZE;
        // SAFETY: nothing else uses these addresses, and nothing unmaps them. Init resets
        // the device before it frees this program's memory.
        *physical = unsafe { share_with_device(SPACE, MEMORY, DMA, frame, address) }?;
        delete(frame)?;
    }
    Ok(frames)
}

/// Some versions of QEMU keep the sounds of a driver that crashed, also after a reset, and
/// say later that they were played. The next driver never had those. They let go of them
/// when the stream is released, and then it takes another reset.
///
/// # Safety
/// The device was just reset, and nothing may use [`FIRST_CONTROL_PAGE`].
unsafe fn forget_old_sounds(device: &Device) -> Result<(), Problem> {
    device.negotiate(0)?;
    // SAFETY: passed on to the caller.
    let queue = unsafe { device.queue(CONTROL, SPACE, MEMORY, DMA, FIRST_CONTROL_PAGE) }?;
    let mut control = Control(queue);
    device.start();
    if let Ok(stream) = control.prepare_stream(device) {
        // If it can't do that, there is nothing more to try.
        let _ = control.ask(&[request::RELEASE, stream]);
    }
    let end = clock() + PATIENCE;
    let wait = || {
        sleep(1);
        clock() < end
    };
    match device.reset(wait) {
        true => Ok(()),
        false => Err(Problem::Unsupported),
    }
}

impl Control {
    /// Gets a stream ready to play, and returns its number.
    fn prepare_stream(&mut self, device: &Device) -> Result<u32, Problem> {
        let stream = self.find_stream(device.read_own(4))?;
        let stream = stream.ok_or(Problem::Unsupported)?;
        let size = PERIOD_SIZE as u32;
        let settings = u32::from_le_bytes([2, SIGNED_16_BITS, RATE_48000, 0]);
        let all = size * PERIODS as u32;
        self.ask(&[request::SETTINGS, stream, all, size, 0, settings])?;
        self.ask(&[request::PREPARE, stream])?;
        Ok(stream)
    }

    /// Looks for a stream that plays what the sound service makes.
    fn find_stream(&mut self, streams: u32) -> Result<Option<u32>, Problem> {
        // There are never many.
        for stream in 0..streams.min(16) {
            self.ask(&[request::INFO, stream, 1, INFO_SIZE as u32])?;
            let byte = |at| self.0.get_byte(ANSWER + 4 + at);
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
            self.0.put_byte(QUEUE_ROOM + i, byte);
        }
        for i in 0..4 {
            self.0.put_byte(ANSWER + i, 0);
        }
        let has_info = words[0] == request::INFO;
        let parts = [
            Part {
                address: self.0.physical(QUEUE_ROOM),
                length: size_of_val(words) as u32,
                device_writes: false,
            },
            Part {
                address: self.0.physical(ANSWER),
                length: if has_info { ANSWER_SIZE as u32 } else { 4 },
                device_writes: true,
            },
        ];
        // SAFETY: both are in the driver's part of the queue's page.
        unsafe { self.0.send(&parts) };
        let end = clock() + PATIENCE;
        while !self.0.is_done() {
            if clock() > end {
                return Err(Problem::Unsupported);
            }
            sleep(1);
        }
        let status = core::array::from_fn(|i| self.0.get_byte(ANSWER + i));
        match u32::from_le_bytes(status) {
            request::DONE => Ok(()),
            _ => Err(Problem::Unsupported),
        }
    }
}

impl Card {
    fn set_up(location: Location, frames: [u64; FRAMES as usize]) -> Result<Self, Problem> {
        // SAFETY: nothing else uses these addresses. Init resets the device before this
        // program starts, and before it frees the memory.
        let device = unsafe { Device::map(REGISTERS, SPACE, MEMORY, REGISTERS_START, location) }?;
        // SAFETY: as above.
        unsafe { forget_old_sounds(&device) }?;
        device.negotiate(0)?;
        // SAFETY: as above.
        let (control, playing) = unsafe {
            let control = device.queue(CONTROL, SPACE, MEMORY, DMA, CONTROL_PAGE)?;
            let playing = device.ring(PLAYING, true, SPACE, MEMORY, DMA, PLAYING_PAGE)?;
            (Control(control), playing)
        };
        device.start();
        let mut card = Self {
            control,
            playing,
            stream: 0,
            is_on: false,
            frames,
            played: 0,
            device,
        };
        card.stream = card.control.prepare_stream(&card.device)?;
        Ok(card)
    }

    /// Asks the service what to do now.
    fn play_next(&mut self) -> Result<(), Problem> {
        let [count, numbers, rest, _] = tell_service(NEXT, self.playing.busy() as u64, None)?;
        for number in numbers.to_le_bytes().into_iter().take(count as usize) {
            let number = usize::from(number);
            if number >= PERIODS || self.playing.busy() & 1 << number != 0 {
                return Err(Error::BadArgument.into());
            }
            self.play(number)?;
        }
        if rest != 0 && self.is_on && self.playing.busy() == 0 {
            self.control.ask(&[request::STOP, self.stream])?;
            self.is_on = false;
        }
        Ok(())
    }

    fn play(&mut self, number: usize) -> Result<(), Problem> {
        let place = RING_ROOM + number * (HEADER + STATUS);
        self.playing.put_word(place, self.stream);
        let frame = self.frames[number * ROOM / FRAME_SIZE as usize];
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
        // SAFETY: the data is in frames from `share_with_device`, and the rest in the
        // ring's page.
        unsafe { self.playing.send(number, parts) };
        self.playing.notify();
        if !self.is_on {
            self.control.ask(&[request::START, self.stream])?;
            self.is_on = true;
        }
        Ok(())
    }

    /// Takes back the periods that were played, and returns whether there were any.
    fn take_played(&mut self) -> bool {
        let before = self.played;
        while self.playing.take_done().is_some() {
            self.played += 1;
        }
        self.played > before
    }
}
