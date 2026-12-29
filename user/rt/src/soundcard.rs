//! How the driver of a sound card and the sound service talk to each other. The driver
//! only passes sound on to the device, a short [period](PERIOD) at a time.
//!
//! The driver is the one that calls. So the service never waits for it, and if it
//! crashes, the service and all programs go on. They are silent until init has started
//! the driver again.
//!
//! The periods are in frames of the service, two in each. Each belongs to one side at a
//! time. While the driver has them mapped, their memory can't be freed.

use crate::{Notification, netcard::make_shared, object::delete, sound::Sample};
use abi::{Error, FRAME_SIZE, rights};

/// These are for [`crate::service::DRIVER`]. The word is the number of a shared frame,
/// which this returns.
pub const FRAME: u64 = 1;
/// The driver is ready, and starts without any periods. The word is 1 if there is a card,
/// and then a notification comes with it, for when there is something to do.
pub const CONNECT: u64 = 2;
/// The word has a bit for each period that the card still has. Returns how many more
/// there are, then their numbers in order, each in a byte, and then 1 if the card should
/// turn off until there are more.
pub const NEXT: u64 = 3;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;

/// How many samples the card gets at once, which are 10 milliseconds.
pub const PERIOD: usize = 480;
pub const PERIODS: usize = 8;
/// How much room there is for each, in bytes.
pub const ROOM: usize = 2048;
pub const PERIOD_SIZE: usize = PERIOD * size_of::<Sample>();
const _: () = assert!(PERIOD_SIZE <= ROOM);

/// How many shared frames there are.
pub const FRAMES: u64 = (PERIODS * ROOM) as u64 / FRAME_SIZE;

/// Only for tests: with argument 1, the driver crashes when it has played this many
/// periods, which is one second.
pub const CRASH_AFTER: usize = 100;

/// What the service has of the card.
pub struct Card {
    /// The shared frames, and where they are mapped.
    frames: [u64; FRAMES as usize],
    start: u64,
    /// How to wake the driver, while there is one.
    driver: Option<Notification>,
    /// Whether it was woken since it last called.
    was_woken: bool,
    /// Bits for the periods that the driver has.
    busy: u32,
    /// The numbers of those that it gets next: the first one, and how many.
    first: usize,
    count: usize,
    should_rest: bool,
}

impl Card {
    /// Makes the frames. There is no driver yet.
    ///
    /// # Safety
    /// Nothing in this program may use the [`FRAMES`] pages from `start` on, ever.
    pub unsafe fn new(space: u64, memory: u64, start: u64) -> Result<Self, Error> {
        let mut frames = [0; FRAMES as usize];
        // SAFETY: passed on to the caller.
        unsafe { make_shared(space, memory, start, &mut frames) }?;
        Ok(Self {
            frames,
            start,
            driver: None,
            was_woken: false,
            busy: 0,
            first: 0,
            count: 0,
            should_rest: false,
        })
    }

    /// The frame for [`FRAME`], and the rights to pass on.
    pub fn frame(&self, number: u64) -> Option<(u64, u8)> {
        let frame = self.frames.get(usize::try_from(number).ok()?)?;
        Some((*frame, rights::READ | rights::WRITE))
    }

    /// For [`CONNECT`]. Init has stopped the card since the last driver. What that had is
    /// lost.
    pub fn connect(&mut self, driver: Option<Notification>) -> Result<(), Error> {
        self.forget_driver()?;
        self.driver = driver;
        Ok(())
    }

    fn forget_driver(&mut self) -> Result<(), Error> {
        self.was_woken = false;
        self.busy = 0;
        self.count = 0;
        self.should_rest = false;
        match self.driver.take() {
            Some(old) => delete(old.0),
            None => Ok(()),
        }
    }

    pub fn has_driver(&self) -> bool {
        self.driver.is_some()
    }

    /// Finds out whether the driver is gone. That can wake it for nothing.
    pub fn check_driver(&mut self) -> Result<(), Error> {
        match self.driver {
            // Init stopped the card before it freed this.
            Some(driver) if driver.notify().is_err() => self.forget_driver(),
            _ => Ok(()),
        }
    }

    /// The first half of [`NEXT`]: what the card still has.
    pub fn update(&mut self, busy: u64) {
        self.busy &= busy as u32;
    }

    /// The second half: what the driver gets.
    pub fn give(&mut self) -> [u64; 4] {
        self.was_woken = false;
        let count = core::mem::take(&mut self.count);
        let mut numbers = 0;
        for i in 0..count {
            let number = (self.first + i) % PERIODS;
            self.busy |= 1 << number;
            numbers |= (number as u64) << (8 * i);
        }
        self.first = (self.first + count) % PERIODS;
        let rest = core::mem::take(&mut self.should_rest);
        [count as u64, numbers, rest.into(), 0]
    }

    /// Wakes the driver if there is something to do for it.
    pub fn wake_driver(&mut self) -> Result<(), Error> {
        if (self.count > 0 || self.should_rest) && !self.was_woken {
            self.was_woken = true;
            self.check_driver()?;
        }
        Ok(())
    }

    /// How many periods wait to be played.
    pub fn waiting(&self) -> usize {
        self.busy.count_ones() as usize + self.count
    }

    /// Plays one more period, unless there are too many.
    pub fn play(&mut self, samples: &[Sample; PERIOD]) {
        let number = (self.first + self.count) % PERIODS;
        if self.count == PERIODS || self.busy & 1 << number != 0 {
            return;
        }
        let place = (self.start + (number * ROOM) as u64) as *mut [Sample; PERIOD];
        // SAFETY: it's mapped, there is enough room, and the card doesn't have it.
        unsafe { place.write_volatile(*samples) };
        self.count += 1;
        self.should_rest = false;
    }

    /// Turns the card off until the next [`Self::play`].
    pub fn rest(&mut self) {
        self.should_rest = true;
    }
}
