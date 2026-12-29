//! The page where init says which services there are. A program that got it can
//! only read it, and learns nothing but this.

use core::sync::atomic::{AtomicU32, Ordering};

/// Where init and the shell map it. The page tables for the start page are enough.
pub const ADDRESS: u64 = abi::START_PAGE + abi::FRAME_SIZE;

pub const NAME: usize = 16;
pub const MAX: usize = 21;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum State {
    /// Until the services that it uses are ready.
    Waiting = 1,
    Starting,
    Ready,
    /// It finished, or crashed too often.
    Stopped,
}

/// Never changes, apart from the numbers.
#[repr(C)]
pub struct Entry {
    name: [u8; NAME],
    /// Zero for entries that aren't used.
    state: AtomicU32,
    restarts: AtomicU32,
}

#[repr(C)]
pub struct List([Entry; MAX]);

const _: () = assert!(size_of::<List>() <= abi::FRAME_SIZE as usize);

impl List {
    /// Finds the list in memory.
    ///
    /// # Safety
    /// The frame that init handed out must be mapped there, and stay.
    pub unsafe fn at(address: u64) -> &'static Self {
        // SAFETY: the caller guarantees it, and the numbers are atomic.
        unsafe { &*(address as *const Self) }
    }

    /// Writes the names into a new page, where every service waits.
    ///
    /// # Safety
    /// A page that only this program can write to must be mapped there, and stay.
    /// Nobody else may use it yet.
    pub unsafe fn create<'a>(address: u64, names: impl Iterator<Item = &'a str>) -> &'static Self {
        let entries = address as *mut Entry;
        for (i, name) in names.take(MAX).enumerate() {
            let mut copy = [0; NAME];
            let length = name.len().min(NAME);
            copy[..length].copy_from_slice(&name.as_bytes()[..length]);
            // SAFETY: it's inside the page, as checked above.
            unsafe {
                entries.add(i).write(Entry {
                    name: copy,
                    state: AtomicU32::new(State::Waiting as u32),
                    restarts: AtomicU32::new(0),
                });
            }
        }
        // SAFETY: the caller guarantees it.
        unsafe { Self::at(address) }
    }

    pub fn update(&self, i: usize, state: State, restarts: u32) {
        self.0[i].restarts.store(restarts, Ordering::Relaxed);
        self.0[i].state.store(state as u32, Ordering::Release);
    }

    /// The name of every service, its state and how often it was restarted.
    pub fn iter(&self) -> impl Iterator<Item = (&str, State, u32)> {
        self.0.iter().filter_map(|entry| {
            let state = match entry.state.load(Ordering::Acquire) {
                1 => State::Waiting,
                2 => State::Starting,
                3 => State::Ready,
                4 => State::Stopped,
                _ => return None,
            };
            let name = entry.name.split(|byte| *byte == 0).next()?;
            let restarts = entry.restarts.load(Ordering::Relaxed);
            Some((str::from_utf8(name).ok()?, state, restarts))
        })
    }
}
