//! Slows down those who guess passwords, wherever they do that.

use accounts_protocol::Name;
use alloc::{string::String, vec::Vec};
use core::fmt::Write;

/// So many wrong ones in a row are just someone who types badly.
const FREE: u32 = 5;
/// How long the first wait is, in milliseconds. Each one after that is twice as long.
const FIRST_WAIT: u64 = 30_000;
const LONGEST_WAIT: u64 = 15 * 60_000;

/// How long the wait is after so many wrong ones.
fn wait(count: u32) -> u64 {
    match count.checked_sub(FREE) {
        Some(over) => (FIRST_WAIT << over.min(8)).min(LONGEST_WAIT),
        None => 0,
    }
}

struct Wrong {
    name: Name,
    count: u32,
    /// Nobody can try before this time.
    until: u64,
}

/// Wrong passwords since the last right one, for each user. Times are in milliseconds since the
/// computer started.
///
/// The counts are also in a file, or a restart would be a way around the wait. It has a line
/// like `bob 7` for each user. It doesn't say when, because the clock can be wrong or be set:
/// after a restart, each wait starts again from the beginning.
#[derive(Default)]
pub struct Attempts(Vec<Wrong>);

impl Attempts {
    /// Returns nothing if the file makes no sense.
    pub fn read(text: &str, now: u64) -> Option<Self> {
        let read = |line: &str| {
            let (name, count) = line.split_once(' ')?;
            let count = count.parse().ok()?;
            Name::is_fine(name).then(|| Wrong {
                name: Name::new(name),
                count,
                until: now + wait(count),
            })
        };
        text.lines().map(read).collect::<Option<_>>().map(Self)
    }

    /// What `read` reads. It's empty if there is nothing to remember.
    pub fn write(&self) -> String {
        let mut text = String::new();
        for wrong in &self.0 {
            // This only fails without memory, and then the program ends anyway.
            let _ = writeln!(text, "{} {}", wrong.name.as_str(), wrong.count);
        }
        text
    }

    /// How long this user still has to wait.
    pub fn left(&self, name: Name, now: u64) -> u64 {
        let wrong = self.0.iter().find(|wrong| wrong.name == name);
        wrong.map_or(0, |wrong| wrong.until.saturating_sub(now))
    }

    pub fn may_try(&self, name: Name, now: u64) -> bool {
        self.left(name, now) == 0
    }

    pub fn was_wrong(&mut self, name: Name, now: u64) {
        let place = self.0.iter().position(|wrong| wrong.name == name);
        let place = place.unwrap_or_else(|| {
            self.0.push(Wrong {
                name,
                count: 0,
                until: 0,
            });
            self.0.len() - 1
        });
        let wrong = &mut self.0[place];
        wrong.count = wrong.count.saturating_add(1);
        wrong.until = now + wait(wrong.count);
    }

    /// Also for when the user is gone. Returns whether there was anything to forget.
    pub fn forget(&mut self, name: Name) -> bool {
        let before = self.0.len();
        self.0.retain(|wrong| wrong.name != name);
        self.0.len() != before
    }
}
