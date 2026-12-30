//! The sound service. It adds up what several programs play, and passes the result on to
//! the driver of the sound card. The driver calls this service and never the other way
//! round, so this goes on while init restarts it.
//!
//! It also decides how loud everything and each program is. Init and the shell decide who may
//! play, and init who may change the volume. There is no way to listen to anything. A
//! program can't hold up the others: one that is too slow is silent for a moment.

#![no_std]
#![no_main]

mod programs;

use abi::{Error, rights};
use core::num::NonZeroU32;
use programs::{Programs, is_connection};
use rt::{
    Extra, Log, Message, Notification, Received, clock,
    object::delete,
    reply_with,
    service::{self, CALLS, DRIVER, EXTRAS},
    sound::{
        AT_ONCE, BUFFER, BUSY, CHANGE, CONNECT, EVERYTHING, LOOK, MAY_CHANGE, MAY_PLAY, NAME,
        NO_CARD, NOT_YET, OK, PLAY, REFUSED, TAKE_BACK,
    },
    soundcard::{self, Card, PERIOD},
};
use sound_core::{LOUDEST, Mixer, Volume};

rt::entry!(main);

/// What init's service list grants.
const LOG: Log = Log(EXTRAS);
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 3;

/// Where the memory for the driver goes. Nothing else uses addresses like that.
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
/// How long there can be no driver before there is no sound, in milliseconds. Init soon
/// starts one that crashed, unless that happens too often.
const PATIENCE: u64 = 10_000;

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

// Otherwise, whoever may do one of these could do another one too.
const _: () = assert!(DRIVER != MAY_PLAY && DRIVER != MAY_CHANGE && MAY_PLAY != MAY_CHANGE);

/// Whether there is something to play sound with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// No driver ever said so, and this is how long to wait for one.
    Unknown {
        until: u64,
    },
    Missing,
    Here,
    /// There is a card, but its driver crashed.
    Lost {
        until: u64,
    },
}

struct Service {
    mixer: &'static mut Mixer<MAX_PROGRAMS>,
    /// How loud everything is.
    volume: Volume,
    programs: Programs,
    card: Card,
    state: State,
    /// When the card last had something to play, while it's on.
    last_sound: Option<u64>,
}

fn run() -> Result<(), Error> {
    // Too large for the stack.
    static mut MIXER: Mixer<MAX_PROGRAMS> = Mixer::EMPTY;
    let mixer = &raw mut MIXER;
    // SAFETY: this function runs once, and nothing else uses it.
    let mixer = unsafe { &mut *mixer };

    let mut service = Service {
        mixer,
        volume: Volume::DEFAULT,
        programs: Programs::new()?,
        // SAFETY: nothing else uses these addresses.
        card: unsafe { Card::new(SPACE, MEMORY, CARD_START) }?,
        state: State::Unknown {
            until: clock() + PATIENCE,
        },
        last_sound: None,
    };
    service::ready()?;

    let mut next_check = 0;
    loop {
        if clock() >= next_check {
            service.card.check_driver()?;
            service.programs.free_dead(service.mixer)?;
            next_check = clock() + CHECK_EVERY;
        }
        service.fill_card();
        service.card.wake_driver()?;
        service.check_state();
        service.programs.tell_about_room(service.mixer);
        let limit = next_check.saturating_sub(clock()) as u32;
        let limit = NonZeroU32::new(limit).unwrap_or(NonZeroU32::MIN);
        match CALLS.recv_for(true, limit) {
            Ok(request) => service.answer(&request)?,
            Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
    }
}

impl Service {
    /// Mixes enough for the next moment.
    fn fill_card(&mut self) {
        if !self.card.has_driver() || (self.last_sound.is_none() && self.mixer.is_empty()) {
            return;
        }
        let waiting = self.card.waiting();
        for ahead in waiting..AHEAD {
            // Some may be about to add more. There is time until the card has
            // nothing left, so nobody else has to wait.
            let is_early = ahead > 0 && !self.mixer.all_have(PERIOD);
            if self.mixer.is_empty() || is_early {
                break;
            }
            let mut period = [[0; 2]; PERIOD];
            self.mixer.mix(&mut period);
            self.card.play(&period);
            self.last_sound = Some(clock());
        }
        if waiting == 0 && self.last_sound.is_some_and(|l| clock() > l + REST_AFTER) {
            self.card.rest();
            self.last_sound = None;
        }
    }

    fn check_state(&mut self) {
        match self.state {
            State::Here if !self.card.has_driver() => {
                let until = clock() + PATIENCE;
                self.state = State::Lost { until };
            }
            State::Unknown { until } | State::Lost { until } if clock() >= until => {
                let _ = LOG.line(format_args!("sound: the driver of the card is gone"));
                self.state = State::Missing;
            }
            _ => {}
        }
        if self.state == State::Missing {
            // Nobody will ever hear this. Those that wait for room find out.
            for program in 0..MAX_PROGRAMS {
                self.mixer.clear(program);
            }
        }
    }

    /// Only init says who the driver is.
    fn on_driver(
        &mut self,
        Message { label, words }: Message,
        capability: &mut Option<u64>,
    ) -> Result<Option<(Message, Option<(u64, u8)>)>, Error> {
        let mut answer = Message {
            label: soundcard::OK,
            ..Message::default()
        };
        let mut send = None;
        match label {
            soundcard::FRAME => {
                send = self.card.frame(words[0]);
                if send.is_none() {
                    return Ok(None);
                }
            }
            soundcard::CONNECT => {
                self.card.connect(capability.take().map(Notification))?;
                self.last_sound = None;
                let before = self.state;
                self.state = if self.card.has_driver() {
                    State::Here
                } else {
                    State::Missing
                };
                if self.state == State::Missing {
                    let _ = LOG.line(format_args!("sound: there is no sound card"));
                } else if !matches!(before, State::Unknown { .. }) {
                    let _ = LOG.line(format_args!("sound: the card is back"));
                }
            }
            soundcard::NEXT => {
                self.card.update(words[0]);
                self.fill_card();
                answer.words = self.card.give();
            }
            _ => return Ok(None),
        }
        Ok(Some((answer, send)))
    }

    /// For whoever may change how loud everything is. Returns nothing if there is no such thing.
    fn on_control(&mut self, Message { label, words }: Message) -> Option<Message> {
        let mut answer = Message {
            label: OK,
            ..Message::default()
        };
        match label {
            LOOK if self.state == State::Missing => answer.label = NO_CARD,
            LOOK => {
                let found = match words[0].checked_sub(1) {
                    None => Some((EVERYTHING, self.volume)),
                    Some(place) => self.programs.look(usize::try_from(place).ok()?)?,
                };
                if let Some((number, volume)) = found {
                    answer.words[..3].copy_from_slice(&[
                        number,
                        volume.level.into(),
                        volume.muted.into(),
                    ]);
                }
                answer.words[3] = self.programs.changes;
            }
            NAME => answer.words = self.programs.name(words[0])?,
            CHANGE => {
                let volume = Volume {
                    level: words[1].min(LOUDEST.into()) as u32,
                    muted: words[2] != 0,
                };
                if words[0] == EVERYTHING {
                    self.volume = volume;
                    self.mixer.set_volume(volume);
                    self.programs.changes += 1;
                } else {
                    self.programs.set_volume(self.mixer, words[0], volume)?;
                }
            }
            _ => return None,
        }
        Some(answer)
    }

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
        if badge == DRIVER {
            if let Some(result) = self.on_driver(request.message, &mut unused)? {
                (answer, send) = result;
            }
        } else if badge == MAY_PLAY && label == CONNECT && unused.is_some() {
            if self.state == State::Missing {
                answer.label = NO_CARD;
            } else if matches!(self.state, State::Unknown { .. }) {
                answer.label = NOT_YET;
            } else if let Some(notification) = unused.take() {
                let notification = Notification(notification);
                match self.programs.connect(self.mixer, notification, words)? {
                    Some(connection) => {
                        answer.label = OK;
                        send = Some((connection, rights::SEND));
                        made = Some(connection);
                    }
                    None => answer.label = BUSY,
                }
            }
        } else if badge == MAY_CHANGE {
            if let Some(result) = self.on_control(request.message) {
                answer = result;
            }
        } else if is_connection(badge)
            && let Some(program) = self.programs.find(badge)
        {
            match label {
                PLAY | TAKE_BACK if self.state == State::Missing => answer.label = NO_CARD,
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
