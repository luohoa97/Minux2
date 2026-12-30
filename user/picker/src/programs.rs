//! The programs that may ask, and what they asked.

use crate::{ENDPOINT, drops::Hands};
use abi::{Error, rights};
use alloc::{string::String, vec::Vec};
use core::sync::atomic::{AtomicU64, Ordering};
use rt::{
    Endpoint, Notification,
    object::{copy, delete},
};

/// How many programs that may ask can run at once.
const MAX_PROGRAMS: usize = 32;

/// Marks the badge of a connection. The rest counts them.
const CONNECTION: u64 = 1 << 63;
/// Added to it if the portal asks for that program.
pub const FOR_PORTAL: u64 = 1 << 60;

/// How many files were picked so far, for all programs together. So a path with such a number
/// means the same everywhere, also after someone dragged the file to another program.
static NUMBERS: AtomicU64 = AtomicU64::new(0);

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
    /// The numbers and paths of the files that the user picked for it, or that it got from other
    /// programs which had them that way.
    picked: Vec<(u64, String)>,
    /// Which of them was the last one.
    last: usize,
    /// Grants of files that the portal asked for, by their numbers, until the program takes
    /// them.
    kept: Vec<(u64, Endpoint)>,
    pub hands: Hands,
}

impl Program {
    /// Forgets what it asked. The file stays, but nobody gets it any more.
    pub fn forget(&mut self) {
        self.suggestion.clear();
        self.set_answer(Answer::Nothing);
    }

    /// Keeps the path of a file that the user picked.
    pub fn remember(&mut self, path: String) {
        let old = self.picked.iter().position(|(_, old)| *old == path);
        self.last = old.unwrap_or_else(|| {
            let number = NUMBERS.fetch_add(1, Ordering::Relaxed) + 1;
            self.picked.push((number, path));
            self.picked.len() - 1
        });
    }

    /// Keeps the path of a file that was picked for another program, under the same number.
    pub fn also_remember(&mut self, number: u64, path: String) {
        if self.picked.iter().all(|(old, _)| *old != number) {
            self.picked.push((number, path));
        }
    }

    /// The path of a picked file from the user's own directory.
    pub fn picked_path(&self, number: u64) -> Option<&str> {
        let found = self.picked.iter().find(|(this, _)| *this == number);
        found.map(|(_, path)| path.as_str())
    }

    /// Keeps the grant of the last picked file for the program.
    pub fn keep(&mut self, grant: Endpoint) {
        let number = self.number();
        if let Some(old) = self.take(number) {
            let _ = delete(old.0);
        }
        self.kept.push((number, grant));
    }

    pub fn take(&mut self, number: u64) -> Option<Endpoint> {
        let place = self.kept.iter().position(|(of, _)| *of == number)?;
        Some(self.kept.swap_remove(place).1)
    }

    fn drop_kept(&mut self) {
        for (_, grant) in self.kept.drain(..) {
            let _ = delete(grant.0);
        }
    }

    /// The number of the last picked file.
    pub fn number(&self) -> u64 {
        self.picked.get(self.last).map_or(0, |(number, _)| *number)
    }

    /// The name of a picked file, without its directory. 0 stands for the last one.
    pub fn picked_name(&self, number: u64) -> &str {
        let number = if number == 0 { self.number() } else { number };
        let path = self.picked_path(number).unwrap_or("");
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
    /// Returns a new handle for the program and its number, unless there are too many. Takes over
    /// the notification, also then.
    pub fn add(
        &mut self,
        name: String,
        only_reads: bool,
        notification: Notification,
    ) -> Result<Option<(u64, u64)>, Error> {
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
            kept: Vec::new(),
            hands: Hands::default(),
        });
        Ok(Some((connection, self.connections)))
    }

    /// Returns a new handle that asks for the program with this number, if there is one.
    pub fn ask_for(&mut self, number: u64) -> Result<Option<u64>, Error> {
        self.drop_dead();
        let badge = CONNECTION | number;
        match self.find(badge) {
            Some(_) => copy(ENDPOINT, rights::SEND | rights::GRANT, badge | FOR_PORTAL).map(Some),
            None => Ok(None),
        }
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
                program.drop_kept();
                let _ = delete(program.notification.0);
            }
            is_there
        });
    }
}
