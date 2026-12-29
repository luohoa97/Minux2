//! The sound service. It adds up what several programs play, and passes the result on to
//! the driver of the sound card.
//!
//! Init and the shell decide who may play. There is no way to listen to anything. A
//! program can't hold up the others: one that is too slow is silent for a moment.

#![no_std]
#![no_main]

mod programs;

use abi::{Error, kind, rights};
use core::num::NonZeroU32;
use programs::{Programs, is_connection};
use rt::{
    Event, Extra, Log, Message, Notification, Received, clock,
    names::look_up,
    object::{delete, make},
    reply_with,
    service::{self, CALLS, EXTRAS},
    sound::{AT_ONCE, BUFFER, BUSY, CONNECT, MAY_PLAY, NO_CARD, OK, PLAY, REFUSED, TAKE_BACK},
    soundcard::{Card, PERIOD},
};
use sound_core::Mixer;

rt::entry!(main);

/// What init's service list grants.
const LOG: Log = Log(EXTRAS);
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 3;

/// Where the driver's memory goes. Nothing else uses addresses like that.
const CARD_START: u64 = 0x20_0000_0000;

/// How many programs can play at once.
const MAX_PROGRAMS: usize = 8;

/// How many periods the card has at a time. Fewer are played sooner, but there is less
/// time to make the next one.
const AHEAD: usize = 4;

/// How often it looks for programs that are gone, in milliseconds.
const CHECK_EVERY: u64 = 500;
/// How long the card stays on without any sound, in milliseconds.
const REST_AFTER: u64 = 2000;

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

struct Service {
    mixer: &'static mut Mixer<MAX_PROGRAMS>,
    programs: Programs,
    has_card: bool,
}

fn run() -> Result<(), Error> {
    // Too large for the stack.
    static mut MIXER: Mixer<MAX_PROGRAMS> = Mixer::EMPTY;
    let mixer = &raw mut MIXER;
    // SAFETY: this function runs once, and nothing else uses it.
    let mixer = unsafe { &mut *mixer };

    let played = Notification(make(MEMORY, kind::NOTIFICATION)?);
    let driver = look_up("card").map_err(|_| Error::Disconnected)?;
    // SAFETY: nothing else uses these addresses.
    let mut card = unsafe { Card::connect(driver, SPACE, MEMORY, CARD_START, played) }?;
    if card.is_none() {
        let _ = LOG.line(format_args!("sound: there is no sound card"));
    }
    let mut service = Service {
        mixer,
        programs: Programs::new()?,
        has_card: card.is_some(),
    };
    service::ready()?;

    let gone = |_| Error::Disconnected;
    let mut next_check = 0;
    // When the card last had something to play, while it's on.
    let mut last_sound = None;
    loop {
        if clock() >= next_check {
            service.programs.free_dead(service.mixer)?;
            next_check = clock() + CHECK_EVERY;
        }
        if let Some(card) = &mut card
            && (last_sound.is_some() || !service.mixer.is_empty())
        {
            let waiting = card.waiting().map_err(gone)?;
            for ahead in waiting..AHEAD {
                // Some may be about to add more. There is time until the card has
                // nothing left, so nobody else has to wait.
                let is_early = ahead > 0 && !service.mixer.all_have(PERIOD);
                if service.mixer.is_empty() || is_early {
                    break;
                }
                let mut period = [[0; 2]; PERIOD];
                service.mixer.mix(&mut period);
                card.play(&period).map_err(gone)?;
                last_sound = Some(clock());
            }
            if waiting == 0 && last_sound.is_some_and(|last| clock() > last + REST_AFTER) {
                card.rest().map_err(gone)?;
                last_sound = None;
            }
            service.programs.tell_about_room(service.mixer);
        }
        let limit = next_check.saturating_sub(clock()) as u32;
        let limit = NonZeroU32::new(limit).unwrap_or(NonZeroU32::MIN);
        match CALLS.recv_or_wait(true, played, Some(limit)) {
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
            message: Message { label, words },
            capability: mut unused,
        } = *request;
        let mut answer = Message {
            label: REFUSED,
            ..Message::default()
        };
        let mut send = None;
        let mut made = None;
        if badge == MAY_PLAY && label == CONNECT && unused.is_some() {
            if !self.has_card {
                answer.label = NO_CARD;
            } else if let Some(notification) = unused.take() {
                let notification = Notification(notification);
                match self.programs.connect(self.mixer, notification)? {
                    Some(connection) => {
                        answer.label = OK;
                        send = Some((connection, rights::SEND));
                        made = Some(connection);
                    }
                    None => answer.label = BUSY,
                }
            }
        } else if is_connection(badge)
            && let Some(program) = self.programs.find(badge)
        {
            match label {
                BUFFER => {
                    if let Some(frame) = self.programs.add_buffer(program)? {
                        answer.label = OK;
                        send = Some((frame, rights::READ | rights::WRITE));
                        made = Some(frame);
                    }
                }
                PLAY if words[0] <= AT_ONCE as u64 => {
                    if let Some(samples) = self.programs.samples(program, words[0] as usize) {
                        let count = self.mixer.add(program, samples);
                        self.programs
                            .set_wants_room(program, count < words[0] as usize);
                        answer.label = OK;
                        answer.words[0] = count as u64;
                        answer.words[1] = self.mixer.waiting(program) as u64;
                    }
                }
                TAKE_BACK => {
                    let keep = usize::try_from(words[0]).unwrap_or(usize::MAX);
                    answer.label = OK;
                    answer.words[0] = self.mixer.take_back(program, keep) as u64;
                    answer.words[1] = self.mixer.waiting(program) as u64;
                }
                _ => {}
            }
        }
        let extra = Extra {
            send,
            accept: false,
        };
        // The caller may be gone.
        let _ = reply_with(answer, extra);
        for handle in [unused, made].into_iter().flatten() {
            delete(handle)?;
        }
        Ok(())
    }
}
