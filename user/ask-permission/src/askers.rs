//! The shells that ask, and how far each question is.

use crate::ENDPOINT;
use abi::{Error, rights};
use alloc::vec::Vec;
use permissions_core::Question;
use rt::{
    Notification,
    object::{copy, delete},
    permissions::{Answer, CONNECTION},
};

/// How many can be connected at once.
const MAX_ASKERS: usize = 32;

pub enum State {
    /// It asked nothing yet.
    Nothing,
    /// The user has to see this first.
    Waiting(Question),
    Done(Answer),
}

pub struct Asker {
    /// No other one ever has the same.
    pub badge: u64,
    /// What it may do: ask, or manage the answers.
    pub purpose: u64,
    /// It's gone when the asker is.
    notification: Notification,
    pub text: Vec<u8>,
    pub state: State,
}

#[derive(Default)]
pub struct Askers {
    askers: Vec<Asker>,
    connections: u64,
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
            state: State::Nothing,
        });
        Ok(Some(connection))
    }

    pub fn find(&mut self, badge: u64) -> Option<&mut Asker> {
        self.askers.iter_mut().find(|asker| asker.badge == badge)
    }

    /// The question that waits for the longest time, and who asks.
    pub fn next(&self) -> Option<(u64, Question)> {
        self.askers.iter().find_map(|asker| match &asker.state {
            State::Waiting(question) => Some((asker.badge, question.clone())),
            _ => None,
        })
    }

    /// Forgets those that ended.
    pub fn drop_dead(&mut self) {
        self.askers.retain(|asker| {
            let is_there = asker.notification.notify().is_ok();
            if !is_there {
                let _ = delete(asker.notification.0);
            }
            is_there
        });
    }
}
