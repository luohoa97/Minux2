//! Keeps the user's own hatpaks new, by starting `hatpak update` now and then. A service does that
//! for everyone's. This program does it for the user, because it's there as long as they are, and
//! has what the command needs.

use core::num::NonZeroU32;
use minux_libc::processes::start_command;
use rt::clock;

const COMMAND: &str = "hatpak";
const MINUTE: u64 = 60_000;
/// First, the desktop gets some time to start.
const START: u64 = MINUTE;
const AGAIN: [u64; 3] = [5 * MINUTE, 30 * MINUTE, 60 * MINUTE];
const LATER: u64 = 6 * 60 * MINUTE;

pub struct Updates {
    /// When to start it. Nothing while it runs, or if this system doesn't have it.
    next: Option<u64>,
    failed: usize,
    /// Nobody uses an old version before the first time, because all programs of the user came
    /// from this one.
    is_first: bool,
}

impl Updates {
    pub fn new() -> Self {
        Self {
            next: Some(clock() + START),
            failed: 0,
            is_first: true,
        }
    }

    /// How long to wait for that at most, in milliseconds.
    pub fn left(&self) -> Option<NonZeroU32> {
        let left = self.next?.saturating_sub(clock());
        NonZeroU32::new(left.clamp(1, u32::MAX.into()) as u32)
    }

    pub fn start(&mut self) {
        if self.next.is_none_or(|next| next > clock()) {
            return;
        }
        let arguments: &[&str] = match self.is_first {
            true => &["update", "--user", "--tidy"],
            false => &["update", "--user"],
        };
        self.next = None;
        self.is_first = false;
        // If it can't start now, it's missing or there is no memory. The next login tries again.
        let _ = start_command(COMMAND, arguments);
    }

    /// Whether the program that ended was this one.
    pub fn ended(&mut self, name: &str, how: i32) -> bool {
        if name != COMMAND {
            return false;
        }
        let wait = match how {
            0 => None,
            _ => AGAIN.get(self.failed),
        };
        self.failed = wait.map_or(0, |_| self.failed + 1);
        self.next = Some(clock() + wait.copied().unwrap_or(LATER));
        true
    }
}
