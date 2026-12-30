//! Decides what a downloaded program gets beyond what it starts with, by asking the user, and
//! remembers the answers. See [`rt::permissions`] for how that works.
//!
//! It has nothing of its own to give. For each program that runs, it has what the shell
//! offered for it, and hands over one of those after a yes. Another program draws the
//! questions, and knows nothing about any of this.

#![no_std]
#![no_main]

extern crate alloc;

mod answers;
mod askers;

use abi::{Error, rights};
use alloc::string::String;
use answers::Answers;
use askers::{Askers, State};
use core::num::NonZeroU32;
use permissions_core::{Record, list, parse, question, question_about};
use rt::{
    Endpoint, Extra, Log, Message, Notification, Received,
    accounts::Action,
    clock,
    object::delete,
    permissions::{
        ALLOWED, ANSWER, ASK, Answer, CONFIRM, CONNECT, CONNECTION, DENIED, FORGET, GIVE, LIST,
        LOOK_EVERY, MAX_TEXT, NO_ANSWER, OK, REFUSED, SEAL, Screen, TEXT, TO_ASK, TO_CONFIRM,
        TO_MANAGE, WAITING, label_for, split_label,
    },
    picker::{SHORT, bytes, words},
    reply_with,
    service::{self, CALLS, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 2;
const LOG: Log = Log(EXTRAS + 3);
/// The directory for the answers, to read and write.
const ANSWERS: Endpoint = Endpoint(EXTRAS + 4);
/// The program that draws the questions.
const SCREEN: Screen = Screen(Endpoint(EXTRAS + 5));

struct Service {
    askers: Askers,
    answers: Answers,
    /// What the user sees, by the badge of whoever asks and the number of the want.
    shown: Option<(u64, usize)>,
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => {
            let _ = LOG.line(format_args!("permissions: {error:?}"));
            1
        }
    }
}

fn run() -> Result<(), Error> {
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(SPACE, MEMORY, |_| {}) }?;
    // Init sets it for whoever is logged in.
    let user = rt::start::page()
        .variable("USER_ID")
        .ok_or(Error::BadArgument)?;
    let answers = Answers::new(ANSWERS, user, SPACE, MEMORY).map_err(|_| Error::Disconnected)?;
    let mut service = Service {
        askers: Askers::default(),
        answers,
        shown: None,
    };
    service::ready()?;
    let mut next_look = 0;
    loop {
        // While there is a question, this also looks for the answer.
        let request = match service.shown {
            None => CALLS.recv_with(true),
            Some(_) => CALLS.recv_for(true, NonZeroU32::new(LOOK_EVERY as u32).unwrap()),
        };
        match request {
            Ok(request) => service.answer(&request)?,
            Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
        if service.shown.is_none() || clock() >= next_look {
            service.look();
            next_look = clock() + LOOK_EVERY;
        }
    }
}

impl Service {
    fn answer(&mut self, request: &Received) -> Result<(), Error> {
        let mut unused = request.capability;
        let mut result = [0; 4];
        // What goes back, and whether this has to delete it then.
        let (mut send, mut is_new) = (None, false);
        let Message { label, words } = request.message;
        let label = if request.badge & CONNECTION == 0 {
            match (label, unused.take()) {
                (CONNECT, Some(notification)) if matches!(words[0], TO_ASK..=TO_CONFIRM) => {
                    let made = self.askers.add(words[0], Notification(notification))?;
                    send = made.map(|connection| (connection, rights::SEND | rights::GRANT));
                    is_new = true;
                    if made.is_some() { OK } else { REFUSED }
                }
                (_, other) => {
                    unused = other;
                    REFUSED
                }
            }
        } else {
            self.serve(
                request.badge,
                label,
                words,
                &mut unused,
                &mut result,
                &mut send,
            )
        };
        let answer = Message {
            label,
            words: result,
        };
        // The caller may be gone.
        let _ = reply_with(
            answer,
            Extra {
                send,
                accept: false,
            },
        );
        let made = send.filter(|_| is_new).map(|(handle, _)| handle);
        for handle in [unused, made].into_iter().flatten() {
            delete(handle)?;
        }
        Ok(())
    }

    /// Answers someone with a connection. Returns the label, and changes the words and what
    /// goes along. Takes a capability only if it keeps that.
    fn serve(
        &mut self,
        badge: u64,
        label: u64,
        input: [u64; 4],
        capability: &mut Option<u64>,
        result: &mut [u64; 4],
        send: &mut Option<(u64, u8)>,
    ) -> u64 {
        let Some(asker) = self.askers.find(badge) else {
            return REFUSED;
        };
        let (label, length, place) = split_label(label);
        let number = input[0] as usize;
        // The program itself has a sealed one, and can say nothing about itself any more.
        match (asker.purpose, asker.is_sealed, label) {
            (_, false, TEXT) => {
                let fits = length <= SHORT && place <= asker.text.len();
                if !fits || place + length > MAX_TEXT {
                    return REFUSED;
                }
                asker.text.truncate(place);
                asker.text.extend(&bytes(input)[..length]);
                OK
            }
            (TO_ASK, false, GIVE) if number <= asker.given.len() => {
                let Some(handle) = capability.take() else {
                    return REFUSED;
                };
                match asker.given.get_mut(number) {
                    // The same again, because the reply was late.
                    Some(old) => {
                        let _ = delete(core::mem::replace(old, handle));
                    }
                    None => asker.given.push(handle),
                }
                OK
            }
            (TO_ASK, false, SEAL) => {
                let text = str::from_utf8(&asker.text).ok();
                let Some((program, wants)) = text.and_then(parse) else {
                    return REFUSED;
                };
                if wants.len() != asker.given.len() {
                    return REFUSED;
                }
                asker.states.resize_with(wants.len(), || State::Nothing);
                (asker.program, asker.wants) = (Some(program), wants);
                asker.is_sealed = true;
                OK
            }
            // Whoever sent it only missed the reply.
            (TO_ASK, true, SEAL) => OK,
            (TO_ASK, true, ASK) => self.askers.ask(badge, number),
            // Another one needs another connection, but the reply can have been late.
            (TO_CONFIRM, _, CONFIRM) if asker.action.is_some() => OK,
            (TO_CONFIRM, _, CONFIRM) => {
                asker.action = Action::from_words(input);
                if asker.action.is_none() {
                    return REFUSED;
                }
                asker.states.push(State::Nothing);
                self.askers.ask(badge, 0)
            }
            (TO_CONFIRM, _, ANSWER) => match asker.states.first() {
                None | Some(State::Nothing) => REFUSED,
                Some(State::Waiting(_)) => WAITING,
                Some(State::Done(Answer::Allowed)) => ALLOWED,
                Some(State::Done(Answer::Denied { .. })) => DENIED,
                Some(State::Done(Answer::None)) => NO_ANSWER,
            },
            (TO_ASK, true, ANSWER) => match asker.states.get(number) {
                None | Some(State::Nothing) => REFUSED,
                Some(State::Waiting(_)) => WAITING,
                Some(State::Done(Answer::Allowed)) => {
                    *send = Some((asker.given[number], rights::SEND));
                    ALLOWED
                }
                Some(State::Done(Answer::Denied { is_old })) => {
                    result[0] = u64::from(*is_old);
                    DENIED
                }
                Some(State::Done(Answer::None)) => NO_ANSWER,
            },
            (TO_MANAGE, _, LIST) => {
                if number == 0 {
                    match self.answers.all() {
                        Ok(records) => asker.text = list(&records).into_bytes(),
                        Err(_) => return REFUSED,
                    }
                }
                let rest = asker.text.get(number..).unwrap_or(&[]);
                let part = &rest[..rest.len().min(SHORT)];
                *result = words(part);
                label_for(OK, part.len(), 0)
            }
            (TO_MANAGE, _, FORGET) => {
                let text = String::from_utf8_lossy(&asker.text);
                let forgotten = self.answers.forget(|program| match input[0] {
                    1 => program.id == *text,
                    _ => program.name == *text,
                });
                match forgotten {
                    Ok(count) => {
                        result[0] = count;
                        OK
                    }
                    Err(_) => REFUSED,
                }
            }
            _ => REFUSED,
        }
    }

    /// Takes the answer to the question on the screen, and shows the next one.
    fn look(&mut self) {
        self.askers.drop_dead();
        if let Some((badge, number)) = self.shown {
            if self.askers.find(badge).is_none() {
                let _ = SCREEN.cancel();
                self.shown = None;
            } else {
                match SCREEN.answer() {
                    Ok(None) => return,
                    // Init starts it again, and the program can too.
                    Err(_) => self.finish(badge, number, Answer::None),
                    Ok(Some(answer)) => self.finish(badge, number, answer),
                }
            }
        }
        while let Some((badge, number)) = self.askers.next() {
            if self.show(badge, number) {
                self.shown = Some((badge, number));
                return;
            }
        }
    }

    /// Returns whether the user has to answer. They may have done so before, also a moment
    /// ago for someone else.
    fn show(&mut self, badge: u64, number: usize) -> bool {
        let Some(asker) = self.askers.find(badge) else {
            return false;
        };
        if let Some(action) = asker.action {
            // Nobody remembers this answer: it's for this one time.
            let shown = SCREEN.show(&question_about(action), Some(action));
            if let Err(why) = shown {
                let _ = LOG.line(format_args!("permissions: can't ask: {why:?}"));
                asker.states[number] = State::Done(Answer::None);
            }
            return shown.is_ok();
        }
        let (Some(program), Some(want)) = (&asker.program, asker.wants.get(number)) else {
            asker.states[number] = State::Done(Answer::None);
            return false;
        };
        let record = self.answers.find(&program.id);
        let answer = match record.as_ref().and_then(|record| record.answer(want)) {
            Some(true) => Answer::Allowed,
            Some(false) => Answer::Denied { is_old: true },
            None => {
                let text = question(program, want, record.as_ref()).unwrap_or_default();
                match SCREEN.show(&text, None) {
                    Ok(()) => return true,
                    Err(why) => {
                        let _ = LOG.line(format_args!("permissions: can't ask: {why:?}"));
                        Answer::None
                    }
                }
            }
        };
        asker.states[number] = State::Done(answer);
        false
    }

    /// Keeps what the user said.
    fn finish(&mut self, badge: u64, number: usize, answer: Answer) {
        self.shown = None;
        let Some(asker) = self.askers.find(badge) else {
            return;
        };
        if answer != Answer::None
            && let Some(program) = &asker.program
        {
            let old = self.answers.find(&program.id);
            let mut record = old.unwrap_or_else(|| Record::new(program.clone()));
            record.set(&asker.wants[number], answer == Answer::Allowed);
            // If that fails, it holds only until the program ends.
            if let Err(why) = self.answers.keep(&record) {
                let _ = LOG.line(format_args!("permissions: can't keep an answer: {why:?}"));
            }
        }
        asker.states[number] = State::Done(answer);
    }
}
