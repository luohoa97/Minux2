//! Slows down those who guess passwords, wherever they do that.

use accounts_protocol::Name;
use alloc::vec::Vec;

/// So many wrong ones in a row are just someone who types badly.
const FREE: u32 = 5;
/// How long the first wait is, in milliseconds. Each one after that is twice as long.
const FIRST_WAIT: u64 = 30_000;
const LONGEST_WAIT: u64 = 15 * 60_000;

struct Wrong {
    name: Name,
    count: u32,
    /// Nobody can try before this time.
    until: u64,
}

/// Wrong passwords since the last right one, for each user. Times are in milliseconds.
#[derive(Default)]
pub struct Attempts(Vec<Wrong>);

impl Attempts {
    pub fn may_try(&self, name: Name, now: u64) -> bool {
        self.0.iter().all(|w| w.name != name || now >= w.until)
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
        if let Some(over) = wrong.count.checked_sub(FREE) {
            wrong.until = now + (FIRST_WAIT << over.min(8)).min(LONGEST_WAIT);
        }
    }

    /// Also for when the user is gone.
    pub fn forget(&mut self, name: Name) {
        self.0.retain(|wrong| wrong.name != name);
    }
}
