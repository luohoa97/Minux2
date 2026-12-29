//! The network service. It speaks the protocols of the internet, and decides who may
//! reach what. The driver of the network card only moves packets, and the kernel
//! knows nothing about any of this.
//!
//! The decisions are in `net-core`. This half moves data between that, the driver and
//! the programs, as [`rt::network`] describes.
//!
//! It trusts nobody but init, which says who may reach what. A capability for this
//! service that didn't come from here can do nothing.

#![no_std]
#![no_main]

mod link;
mod programs;

use abi::{Error, FRAME_SIZE, kind, rights};
use core::num::NonZeroU32;
use link::Link;
use net_core::stack::{Buffers, Stack, Storage};
use programs::{Programs, is_connection};
use rt::{
    Event, Extra, Log, Message, Notification, Received, clock,
    loader::{WINDOW, add_tables, read_shared},
    names::look_up,
    netcard::Card,
    network::{
        ADDRESS, BUFFER_SIZE, CLOSE, CONNECT, FINISH, FRAME, Failure, GRANT, MAX_RULES, OK, OPEN,
        PING, PONG, RECEIVE, RESOLVE, ROOT, SEND, SHARE, STATE,
    },
    object::{copy, delete, make},
    reply_with,
    service::{self, CALLS, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const LOG: Log = Log(EXTRAS);
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;
/// This program's own endpoint, to make grants and connections from.
const ENDPOINT: u64 = EXTRAS + 3;

/// Where the packets that the driver shares go. Nothing else uses addresses like that.
const PACKETS_START: u64 = 0x20_0000_0000;

/// How often it looks for programs that are gone, in milliseconds.
const CHECK_EVERY: u64 = 500;
/// How often to handle packets in a row before looking at calls.
const ROUNDS: usize = 8;

/// Marks the badge of a grant. Init's own badges are small numbers.
const IS_GRANT: u64 = 1 << 62;
/// There are never this many new grants in a millisecond.
const NUMBERS_PER_MILLISECOND: u64 = 1 << 10;

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

/// What a call gets back, unless it failed.
#[derive(Default)]
struct Answer {
    words: [u64; 4],
    /// A new capability for the caller, and the rights to pass on.
    send: Option<(u64, u8)>,
}

impl From<usize> for Answer {
    fn from(number: usize) -> Self {
        [number as u64, 0, 0, 0].into()
    }
}

impl From<[u64; 4]> for Answer {
    fn from(words: [u64; 4]) -> Self {
        Self { words, send: None }
    }
}

impl From<()> for Answer {
    fn from((): ()) -> Self {
        Self::default()
    }
}

struct Service {
    stack: Stack<'static>,
    programs: Programs,
    /// Copies of what programs share.
    data: &'static mut [u8; BUFFER_SIZE],
}

/// A number that others can't guess, if the CPU can make one. Otherwise it's only
/// different each time.
fn seed(address: [u8; 6]) -> u64 {
    use core::arch::x86_64::{__cpuid, _rdrand64_step, _rdtsc};
    let mut seed = 0;
    if __cpuid(1).ecx & 1 << 30 != 0 {
        // It can fail now and then.
        for _ in 0..10 {
            // SAFETY: the CPU has the instruction.
            if unsafe { _rdrand64_step(&mut seed) } == 1 {
                return seed;
            }
        }
    }
    let _ = LOG.line(format_args!(
        "net: this CPU has no random numbers, so others could guess ours"
    ));
    let [a, b, c, d, e, f] = address;
    // SAFETY: every x86-64 CPU has the instruction.
    let time = unsafe { _rdtsc() };
    // Spreads what differs over all bits, as in SplitMix64.
    let mut mixed = time ^ u64::from_le_bytes([a, b, c, d, e, f, 0, 0]).rotate_left(16) ^ clock();
    mixed = (mixed ^ mixed >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ mixed >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
    mixed ^ mixed >> 31
}

fn run() -> Result<(), Error> {
    // Too large for the stack.
    static mut STORAGE: Storage = Storage::NEW;
    static mut BUFFERS: Buffers = Buffers::NEW;
    static mut DATA: [u8; BUFFER_SIZE] = [0; BUFFER_SIZE];
    let (storage, buffers, data) = (&raw mut STORAGE, &raw mut BUFFERS, &raw mut DATA);
    // SAFETY: this function runs once, and nothing else uses them.
    let (storage, buffers, data) = unsafe { (&mut *storage, &mut *buffers, &mut *data) };

    // For `read_shared`.
    add_tables(MEMORY, SPACE, WINDOW)?;
    let arrivals = Notification(make(MEMORY, kind::NOTIFICATION)?);
    let driver = look_up("card").map_err(|_| Error::Disconnected)?;
    // SAFETY: nothing else uses these addresses.
    let card = unsafe { Card::connect(driver, SPACE, MEMORY, PACKETS_START, arrivals) }?;
    let mut link = Link::new(card);
    let address = link.address();
    if address.is_none() {
        let _ = LOG.line(format_args!("net: there is no network card"));
    }
    let now = clock();
    // Numbers from before a crash must not come back, because grants outlive it.
    let first_grant = now * NUMBERS_PER_MILLISECOND;
    let seed = seed(address.unwrap_or_default());
    let mut service = Service {
        stack: Stack::new(storage, buffers, &mut link, address, seed, first_grant, now),
        programs: Programs::new()?,
        data,
    };
    service::ready()?;

    let mut next_check = 0;
    let mut settings = None;
    loop {
        if clock() >= next_check {
            service.programs.free_dead(&mut service.stack)?;
            next_check = clock() + CHECK_EVERY;
        }
        let mut delay = None;
        for _ in 0..ROUNDS {
            delay = service.stack.poll(&mut link, clock());
            if delay != Some(0) {
                break;
            }
        }
        service.programs.pass_on_news(&mut service.stack);
        if settings != service.stack.settings() {
            settings = service.stack.settings();
            let _ = match settings {
                Some(new) => LOG.line(format_args!("net: this is {}", new.address)),
                None => LOG.line(format_args!("net: lost the address")),
            };
        }
        let left = next_check.saturating_sub(clock());
        let limit = NonZeroU32::new(delay.map_or(left, |delay| delay.min(left)) as u32);
        let limit = limit.unwrap_or(NonZeroU32::MIN);
        let next = if delay == Some(0) || link.was_full() {
            // There is more to do. Bits would come before calls, over and over.
            CALLS.recv_for(true, NonZeroU32::MIN).map(Event::Call)
        } else {
            CALLS.recv_or_wait(true, arrivals, Some(limit))
        };
        match next {
            Ok(Event::Call(request)) => service.answer(&request)?,
            Ok(Event::Bits(_)) | Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
    }
}

impl Service {
    fn answer(&mut self, request: &Received) -> Result<(), Error> {
        let Received {
            badge,
            message,
            capability: mut unused,
        } = *request;
        self.stack.set_time(clock());
        let result = if badge == ROOT {
            self.grant(message)
        } else if is_connection(badge) {
            self.on_connection(badge, message)
        } else if badge & IS_GRANT != 0 {
            self.on_grant(badge & !IS_GRANT, message, &mut unused)
        } else {
            Err(Failure::NotAllowed)
        };
        if let Some(handle) = unused {
            delete(handle)?;
        }
        let (label, Answer { words, send }) = match result {
            Ok(answer) => (OK, answer),
            Err(failure) => (failure as u64, Answer::default()),
        };
        let extra = Extra {
            send,
            accept: false,
        };
        // The caller may be gone.
        let _ = reply_with(Message { label, words }, extra);
        match send {
            Some((handle, _)) => delete(handle),
            None => Ok(()),
        }
    }

    fn grant(&mut self, message: Message) -> Result<Answer, Failure> {
        if message.label != GRANT {
            return Err(Failure::BadArgument);
        }
        let mut rules = [0; 32];
        for (bytes, word) in rules.chunks_mut(8).zip(message.words) {
            bytes.copy_from_slice(&word.to_le_bytes());
        }
        let length = rules.iter().position(|b| *b == 0).unwrap_or(rules.len());
        send_grant(self.stack.grant(&rules[..length])?)
    }

    fn on_grant(
        &mut self,
        grant: u64,
        message: Message,
        capability: &mut Option<u64>,
    ) -> Result<Answer, Failure> {
        let handle = capability.take().ok_or(Failure::BadArgument)?;
        match message.label {
            CONNECT => {
                let connection = self.programs.connect(&mut self.stack, grant, handle)?;
                Ok(Answer {
                    send: Some((connection, rights::SEND)),
                    ..Answer::default()
                })
            }
            SHARE => match self.share(grant, handle, message.words[0]) {
                Ok(new) => {
                    if let Err(failure) = self.programs.keep_while(new, handle) {
                        self.stack.remove_grant(new);
                        return Err(failure);
                    }
                    send_grant(new)
                }
                Err(failure) => {
                    delete(handle)?;
                    Err(failure)
                }
            },
            _ => {
                delete(handle)?;
                Err(Failure::BadArgument)
            }
        }
    }

    fn share(&mut self, grant: u64, frame: u64, length: u64) -> Result<u64, Failure> {
        const { assert!(MAX_RULES <= FRAME_SIZE as usize) };
        let mut rules = [0; MAX_RULES];
        let length = usize::try_from(length).unwrap_or(usize::MAX);
        let rules = rules.get_mut(..length).ok_or(Failure::BadArgument)?;
        read_shared(SPACE, frame, rules)?;
        // Some that ended may still take up room.
        self.programs.free_dead(&mut self.stack)?;
        self.stack.share(grant, rules)
    }

    fn on_connection(&mut self, badge: u64, message: Message) -> Result<Answer, Failure> {
        let client = self.programs.find(badge).ok_or(Failure::Unreachable)?;
        let Message { label, words } = message;
        if label == FRAME {
            let frame = self.programs.add_frame(client)?;
            return Ok(Answer {
                send: Some((frame, rights::READ | rights::WRITE)),
                ..Answer::default()
            });
        }
        let Self {
            stack,
            programs,
            data,
        } = self;
        let mut buffer = programs.buffer(client).ok_or(Failure::BadArgument)?;
        // How much of the buffer to use.
        let size = |length: u64| {
            let length = usize::try_from(length).ok().filter(|l| *l <= BUFFER_SIZE);
            length.ok_or(Failure::BadArgument)
        };
        let port = |word: u64| u16::try_from(word).map_err(|_| Failure::BadArgument);
        let address = |word: u64| (word as u32).into();
        let [a, b, c, _] = words;
        Ok(match label {
            RESOLVE => {
                let name = &mut data[..size(a)?];
                buffer.read(name);
                let found = stack.resolve(client, name)?;
                let mut words = [0; 4];
                for (i, address) in found.iter().enumerate() {
                    words[0] += 1;
                    words[1 + i / 2] |= u64::from(address.to_bits()) << (i % 2 * 32);
                }
                words.into()
            }
            OPEN => stack.open(client, address(a), port(b)?)?.into(),
            STATE => [stack.state(client, a)?, 0, 0, 0].into(),
            SEND => {
                let data = &mut data[..size(b)?];
                buffer.read(data);
                stack.send(client, a, data)?.into()
            }
            RECEIVE => {
                let count = stack.receive(client, a, &mut data[..size(b)?])?;
                buffer.write(&data[..count]);
                count.into()
            }
            FINISH => stack.finish(client, a)?.into(),
            CLOSE => stack.close(client, a)?.into(),
            PING => {
                let data = &mut data[..size(c)?];
                buffer.read(data);
                stack.ping(client, address(a), port(b)?, data)?.into()
            }
            PONG => {
                let pong = stack.pong(client)?;
                let from = pong.from.to_bits().into();
                [from, pong.number.into(), pong.time, pong.length as u64].into()
            }
            ADDRESS => match stack.settings() {
                Some(settings) => [
                    settings.address.to_bits().into(),
                    settings.prefix.into(),
                    settings.router.to_bits().into(),
                    settings.names.to_bits().into(),
                ]
                .into(),
                None => Answer::default(),
            },
            _ => return Err(Failure::BadArgument),
        })
    }
}

/// A program may always pass on what it has. It could also do the work for others
/// itself.
fn send_grant(grant: u64) -> Result<Answer, Failure> {
    let keep = rights::SEND | rights::GRANT;
    let capability = copy(ENDPOINT, keep, IS_GRANT | grant)?;
    Ok(Answer {
        send: Some((capability, keep)),
        ..Answer::default()
    })
}
