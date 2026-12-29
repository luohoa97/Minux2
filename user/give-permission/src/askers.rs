//! The programs that can ask, and how far each question is.

use crate::ENDPOINT;
use abi::{Error, rights};
use alloc::{string::String, vec::Vec};
use permissions_core::Program;
use rt::{
    Notification,
    accounts::Action,
    object::{copy, delete},
    permissions::{Answer, CONNECTION, OK, REFUSED},
};

/// How many can be connected at once. There can't be more programs than that.
const MAX_ASKERS: usize = 64;

pub enum State {
    /// It didn't ask yet.
    Nothing,
    /// The user has to see others first, those with a lower number.
    Waiting(u64),
    /// It stays like this until the program ends, so nobody has to say no twice.
    Done(Answer),
}

pub struct Asker {
    /// No other one ever has the same.
    pub badge: u64,
    /// What it may do: ask, manage the answers, or let the user confirm something.
    pub purpose: u64,
    /// It's gone when the asker is.
    notification: Notification,
    pub text: Vec<u8>,
    /// What the program gets for each want, if the user says yes.
    pub given: Vec<u64>,
    /// From then on it belongs to the program, and the rest is there.
    pub is_sealed: bool,
    pub program: Option<Program>,
    /// Only for those that want the user to confirm something.
    pub action: Option<Action>,
    pub wants: Vec<String>,
    pub states: Vec<State>,
}

#[derive(Default)]
pub struct Askers {
    askers: Vec<Asker>,
    connections: u64,
    questions: u64,
}

impl Askers {
    /// Returns a new handle for the asker, unless there are too many. Takes over the
    /// notification, also then.
    pub fn add(&mut self, purpose: u64, notification: Notification) -> Result<Option<u64>, Error> {
        self.drop_dead();
        if self.askers.len() >= MAX_ASKERS {
            delete(notification.0)?;
            return Ok(None);
        }
        self.connections += 1;
        let badge = CONNECTION | self.connections;
        let connection = copy(ENDPOINT, rights::SEND | rights::GRANT, badge)?;
        self.askers.push(Asker {
            badge,
            purpose,
            notification,
            text: Vec::new(),
            given: Vec::new(),
            is_sealed: false,
            program: None,
            action: None,
            wants: Vec::new(),
            states: Vec::new(),
        });
        Ok(Some(connection))
    }

    pub fn find(&mut self, badge: u64) -> Option<&mut Asker> {
        self.askers.iter_mut().find(|asker| asker.badge == badge)
    }

    /// Puts a question behind all others. Asking again changes nothing.
    pub fn ask(&mut self, badge: u64, number: usize) -> u64 {
        let place = self.questions;
        let state = self.find(badge).and_then(|a| a.states.get_mut(number));
        let Some(state) = state else {
            return REFUSED;
        };
        if matches!(state, State::Nothing) {
            *state = State::Waiting(place);
            self.questions += 1;
        }
        OK
    }

    /// The question that waits for the longest time: who asks, and for what.
    pub fn next(&self) -> Option<(u64, usize)> {
        let all = self.askers.iter().flat_map(|asker| {
            let states = asker.states.iter().enumerate();
            states.filter_map(|(number, state)| match state {
                State::Waiting(place) => Some((*place, (asker.badge, number))),
                _ => None,
            })
        });
        all.min().map(|(_, question)| question)
    }

    /// Forgets those that ended, with everything that they could have got.
    pub fn drop_dead(&mut self) {
        self.askers.retain_mut(|asker| {
            let is_there = asker.notification.notify().is_ok();
            if !is_there {
                let _ = delete(asker.notification.0);
                for handle in asker.given.drain(..) {
                    let _ = delete(handle);
                }
            }
            is_there
        });
    }
}
