//! Locks on parts of files. They only keep out programs that ask for one too, so they
//! protect nothing. Programs that share a file take turns with them, such as two copies of
//! a database.

use files_protocol::{Failure, lock};

/// How many parts one program can have locked. Databases need up to three for each file.
const MAX_LOCKS: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Lock {
    start: u64,
    /// Behind the last byte.
    end: u64,
    node: u32,
    is_there: bool,
    is_write: bool,
}

const NONE: Lock = Lock {
    start: 0,
    end: 0,
    node: 0,
    is_there: false,
    is_write: false,
};

/// Those of one program. All zeros at first, like what it has open.
#[derive(Clone, Copy)]
pub struct Locks([Lock; MAX_LOCKS]);

impl Locks {
    pub const NEW: Self = Self([NONE; MAX_LOCKS]);

    fn of(&self, node: u32) -> impl Iterator<Item = &Lock> {
        let is_on = move |lock: &&Lock| lock.is_there && lock.node == node;
        self.0.iter().filter(is_on)
    }

    /// Whether another program can't have a lock on this part because of these. Says which
    /// kind is in the way.
    pub fn stops(&self, node: u32, (start, end): (u64, u64), is_write: bool) -> Option<u64> {
        let mut found = self
            .of(node)
            .filter(|lock| lock.start < end && start < lock.end && (is_write || lock.is_write));
        let kind = |lock: &Lock| {
            if lock.is_write {
                lock::WRITE
            } else {
                lock::READ
            }
        };
        found.next().map(kind)
    }

    /// Replaces what this program has on a part of a file, with a lock that writes or not,
    /// or with nothing. Changes nothing if there isn't enough room.
    pub fn set(
        &mut self,
        node: u32,
        (start, end): (u64, u64),
        is_write: Option<bool>,
    ) -> Result<(), Failure> {
        let mut new = self.0;
        let mut added = is_write.map(|is_write| Lock {
            start,
            end,
            node,
            is_there: true,
            is_write,
        });
        // What is left behind the part, if it was in the middle of one.
        let mut rest = None;
        for lock in new.iter_mut().filter(|l| l.is_there && l.node == node) {
            // Those of the same kind that touch become one, or there would be more and more.
            if let Some(added) = added.as_mut().filter(|a| a.is_write == lock.is_write)
                && lock.start <= added.end
                && added.start <= lock.end
            {
                added.start = added.start.min(lock.start);
                added.end = added.end.max(lock.end);
                *lock = NONE;
                continue;
            }
            if lock.end <= start || end <= lock.start {
                continue;
            }
            let behind = Lock {
                start: end,
                ..*lock
            };
            lock.end = start;
            if lock.start >= lock.end {
                *lock = NONE;
            }
            if behind.start < behind.end {
                rest = Some(behind);
            }
        }
        for lock in [added, rest].into_iter().flatten() {
            let free = new.iter_mut().find(|lock| !lock.is_there);
            *free.ok_or(Failure::NoSpace)? = lock;
        }
        self.0 = new;
        Ok(())
    }

    /// Removes all on a file.
    pub fn drop_all(&mut self, node: u32) {
        for lock in &mut self.0 {
            if lock.is_there && lock.node == node {
                *lock = NONE;
            }
        }
    }
}
