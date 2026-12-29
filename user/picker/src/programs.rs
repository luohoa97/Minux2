//! The programs that may ask, and what they asked.

use crate::ENDPOINT;
use abi::{Error, rights};
use alloc::{string::String, vec::Vec};
use rt::{
    Endpoint, Notification,
    object::{copy, delete},
};

/// How many programs that may ask can run at once.
const MAX_PROGRAMS: usize = 32;

/// Marks the badge of a connection. The rest counts them.
const CONNECTION: u64 = 1 << 63;

pub enum Answer {
    Nothing,
    /// The window is open.
    Waiting,
    Cancelled,
    File(Endpoint),
}

pub struct Program {
    /// No other program ever has the same.
    pub badge: u64,
    /// It's gone when the program is.
    notification: Notification,
    pub name: String,
    pub suggestion: Vec<u8>,
    pub answer: Answer,
    /// It can't change what it opens.
    pub only_reads: bool,
    /// Whether it can read what it saves now.
    pub and_read: bool,
    /// The paths of the files that the user picked for it. Their places are their numbers.
    picked: Vec<String>,
    /// Which of them was the last one.
    last: usize,
}

impl Program {
    /// Forgets what it asked. The file stays, but nobody gets it any more.
    pub fn forget(&mut self) {
        self.suggestion.clear();
        self.set_answer(Answer::Nothing);
    }

    /// Keeps the path of a file that the user picked.
    pub fn remember(&mut self, path: String) {
        let old = self.picked.iter().position(|old| *old == path);
        self.last = old.unwrap_or_else(|| {
            self.picked.push(path);
            self.picked.len() - 1
        });
    }

    /// The number of the last picked file.
    pub fn number(&self) -> u64 {
        self.last as u64 + 1
    }

    /// The name of the last picked file, without its directory.
    pub fn picked_name(&self) -> &str {
        let path = self.picked.get(self.last).map_or("", |path| path);
        path.rsplit('/').next().unwrap_or("")
    }

    pub fn set_answer(&mut self, answer: Answer) {
        if let Answer::File(grant) = core::mem::replace(&mut self.answer, answer) {
            let _ = delete(grant.0);
        }
    }
}

#[derive(Default)]
pub struct Programs {
    programs: Vec<Program>,
    connections: u64,
}

impl Programs {
    /// Returns a new handle for the program, unless there are too many. Takes over the
    /// notification, also then.
    pub fn add(
        &mut self,
        name: String,
        only_reads: bool,
        notification: Notification,
    ) -> Result<Option<u64>, Error> {
        self.drop_dead();
        if self.programs.len() >= MAX_PROGRAMS {
            delete(notification.0)?;
            return Ok(None);
        }
        self.connections += 1;
        let badge = CONNECTION | self.connections;
        let connection = copy(ENDPOINT, rights::SEND | rights::GRANT, badge)?;
        self.programs.push(Program {
            badge,
            notification,
            name,
            suggestion: Vec::new(),
            answer: Answer::Nothing,
            only_reads,
            and_read: false,
            picked: Vec::new(),
            last: 0,
        });
        Ok(Some(connection))
    }

    pub fn find(&mut self, badge: u64) -> Option<&mut Program> {
        self.programs.iter_mut().find(|p| p.badge == badge)
    }

    /// Forgets the programs that ended.
    pub fn drop_dead(&mut self) {
        self.programs.retain_mut(|program| {
            let is_there = program.notification.notify().is_ok();
            if !is_there {
                program.forget();
                let _ = delete(program.notification.0);
            }
            is_there
        });
    }
}
