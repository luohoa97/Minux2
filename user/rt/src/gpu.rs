//! How to put pictures on the screen, through the driver of the graphics card. Only the
//! compositor gets to call it, and nobody can ask it what the screen shows.
//!
//! A picture is in frames that the caller owns, and hands over one by one. The driver
//! never writes there. It has them mapped, so that nothing else can end up in them while
//! the card could still read them, and lets go of them for the next picture.
//!
//! The driver forgets everything when it restarts. Then it says that it has no picture,
//! and the caller hands over a new one.

use crate::{
    Endpoint, Extra, Message,
    display::Color,
    gpu3d,
    loader::add_tables,
    object::{delete, make, map, unmap},
    pool::{Account, USABLE},
};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use core::num::NonZeroU32;

/// Returns the size that the screen would like to have, and the number of the picture that
/// it has, or 0. The size changes with QEMU's window.
pub const SIZE: u64 = 1;
/// Hands over the next frame of a new picture. The word says which one that is, and the
/// first one starts over.
pub const FRAME: u64 = 2;
/// Replaces the picture by the one that the last frames are for. The words are its width
/// and its height. The screen shows the old one until the first [`DRAW`]. Returns the number
/// of the picture.
pub const PICTURE: u64 = 3;
/// Shows what changed in the picture, all of it at once. Each word is an [`Area`], and 0 is
/// none. The caller may not change the picture until this returns.
pub const DRAW: u64 = 4;

/// Returns a number for [`crate::gpu3d::GIVE`], so that the screen can show a resource of the
/// card instead of a picture in memory.
pub const EXPECT: u64 = 5;
/// Shows such a resource, or what changed in it. The words are its number, its width in the
/// upper half and its height in the lower one, and an [`Area`]. The screen shows it until the
/// next one, or the next [`DRAW`].
pub const SHOW: u64 = 6;
/// Is done with the resource with this number. The screen shows it until there is something
/// else.
pub const FORGET: u64 = 7;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
/// The card takes longer than usual. Try again.
pub const BUSY: u64 = 2;

/// How large a picture can be, in frames. That's enough for 3840 by 2160 pixels.
pub const MOST_FRAMES: u64 = 1 << 13;
/// How wide or high it can be.
pub const MOST: u32 = 1 << 13;
/// Smaller ones make no sense for a desktop.
pub const LEAST: (u32, u32) = (320, 200);

/// How long the driver can take to answer, in milliseconds. That's less than how long init
/// lets a compositor think.
const PATIENCE: NonZeroU32 = NonZeroU32::new(1000).unwrap();

/// How often to ask for the first picture.
const TRIES: u32 = 8;

/// How many frames a picture has.
pub fn frames_for(width: u32, height: u32) -> u64 {
    (u64::from(width) * u64::from(height) * size_of::<Color>() as u64).div_ceil(FRAME_SIZE)
}

/// The closest size that a picture can have.
pub fn possible_size(width: u32, height: u32) -> (u32, u32) {
    let width = width.clamp(LEAST.0, MOST);
    let most = MOST_FRAMES * FRAME_SIZE / size_of::<Color>() as u64 / u64::from(width);
    (width, height.clamp(LEAST.1, MOST.min(most as u32)))
}

/// A part of a picture. The right and the bottom edge are just outside.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
}

impl Area {
    pub const fn is_empty(self) -> bool {
        self.left >= self.right || self.top >= self.bottom
    }

    /// The smallest one that has both.
    pub fn with(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn to_word(self) -> u64 {
        let Self {
            left,
            top,
            right,
            bottom,
        } = self;
        [left, top, right, bottom]
            .into_iter()
            .fold(0, |word, n| word << 16 | u64::from(n))
    }

    pub fn from_word(word: u64) -> Self {
        let part = |shift: u32| (word >> shift) as u16;
        Self {
            left: part(48),
            top: part(32),
            right: part(16),
            bottom: part(0),
        }
    }
}

/// What [`Screen::look`] found out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    Nothing,
    /// The driver has no picture. It restarted, or never got one.
    Lost,
    /// The screen would like a picture of this size.
    Size(u32, u32),
}

/// What the pool calls the memory of the two pictures. The C library's own marks are small
/// numbers, or much larger.
const MARK: u64 = 1 << 12;

/// The compositor's side.
pub struct Screen {
    driver: Endpoint,
    space: u64,
    memory: u64,
    pool: Account,
    start: u64,
    width: u32,
    height: u32,
    /// Which of two places the picture is in. The next one goes to the other.
    place: u64,
    /// How many frames are mapped in each place.
    mapped: [u64; 2],
    /// What the driver calls the picture, or 0.
    number: u64,
    /// The size that the screen wanted the last time.
    wanted: (u32, u32),
    /// The size of what it shows, which can also be a resource.
    shown: (u32, u32),
}

impl Screen {
    /// How many pages of addresses it needs.
    pub const PAGES: u64 = 2 * MOST_FRAMES;

    /// Makes a picture as large as the screen, all black. Its memory comes from `pool`, and
    /// page tables from `memory`.
    ///
    /// # Safety
    /// Nothing in this program may use the [`Self::PAGES`] pages from `start` on, ever.
    pub unsafe fn open(
        driver: Endpoint,
        space: u64,
        memory: u64,
        pool: Account,
        start: u64,
    ) -> Result<Self, Error> {
        let mut screen = Self {
            driver,
            space,
            memory,
            pool,
            start,
            width: 0,
            height: 0,
            place: 0,
            mapped: [0; 2],
            number: 0,
            wanted: (0, 0),
            shown: (0, 0),
        };
        let mut tries = 0;
        let [width, height, ..] = loop {
            // The driver may still be starting.
            match screen.ask(SIZE, [0; 4]) {
                Err(Error::TimedOut) if tries < TRIES => tries += 1,
                result => break result?,
            }
        };
        screen.wanted = (width as u32, height as u32);
        screen.replace(width as u32, height as u32)?;
        Ok(screen)
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn ask(&self, label: u64, words: [u64; 4]) -> Result<[u64; 4], Error> {
        let reply = self.driver.call_for(Message { label, words }, PATIENCE)?;
        match reply.label {
            OK => Ok(reply.words),
            BUSY => Err(Error::TimedOut),
            _ => Err(Error::BadArgument),
        }
    }

    /// Asks the driver whether anything changed. While someone changes the size of QEMU's
    /// window, this waits until it stays the same.
    pub fn look(&mut self) -> News {
        let Ok([width, height, number, _]) = self.ask(SIZE, [0; 4]) else {
            // It says more once it's back.
            return News::Nothing;
        };
        let size = (width as u32, height as u32);
        let before = core::mem::replace(&mut self.wanted, size);
        if number == 0 || number != self.number {
            self.number = 0;
            News::Lost
        } else if size != self.shown && size == before {
            News::Size(size.0, size.1)
        } else {
            News::Nothing
        }
    }

    fn address(&self, place: u64, page: u64) -> u64 {
        self.start + (place * MOST_FRAMES + page) * FRAME_SIZE
    }

    /// Replaces the picture by a black one of another size. If that fails, nothing changes.
    pub fn replace(&mut self, width: u32, height: u32) -> Result<(), Error> {
        if possible_size(width, height) != (width, height) {
            return Err(Error::BadArgument);
        }
        let new = 1 - self.place;
        let result = self
            .hand_over(new, frames_for(width, height))
            .and_then(|()| {
                let size = [width.into(), height.into(), 0, 0];
                self.ask(PICTURE, size)
            });
        let old = match result {
            Ok([number, ..]) => {
                (self.width, self.height) = (width, height);
                self.shown = (width, height);
                self.number = number;
                self.place = new;
                1 - new
            }
            Err(_) => new,
        };
        self.free(old);
        result.map(|_| ())
    }

    /// Makes frames, maps them, and gives them to the driver as well.
    fn hand_over(&mut self, place: u64, count: u64) -> Result<(), Error> {
        while self.mapped[place as usize] < count {
            let region = self.pool.take(MARK + place)?;
            let mut result = Ok(());
            for _ in 0..USABLE.min(count - self.mapped[place as usize]) {
                result = self.add_frame(place, region);
                if result.is_err() {
                    break;
                }
            }
            delete(region)?;
            result?;
        }
        Ok(())
    }

    fn add_frame(&mut self, place: u64, region: u64) -> Result<(), Error> {
        let page = self.mapped[place as usize];
        let frame = make(region, kind::FRAME)?;
        let address = self.address(place, page);
        // SAFETY: nobody uses that address, as `open` demands. The driver only reads, and
        // Rust code never has references to it.
        let map = || unsafe { map(self.space, frame, address, access::READ_WRITE) };
        let mut result = match map() {
            Err(Error::NoPageTable) => {
                add_tables(self.memory, self.space, address).and_then(|()| map())
            }
            result => result,
        };
        if result.is_ok() {
            self.mapped[place as usize] += 1;
            let request = Message {
                label: FRAME,
                words: [page, 0, 0, 0],
            };
            // The card's address of a frame is only for those who could also write there.
            let extra = Extra {
                send: Some((frame, rights::READ | rights::WRITE)),
                accept: false,
            };
            let reply = self.driver.call_with_for(request, extra, PATIENCE);
            result = reply.and_then(|reply| match reply.message.label {
                OK => Ok(()),
                _ => Err(Error::BadArgument),
            });
        }
        delete(frame)?;
        result
    }

    /// Gives the memory of a place back.
    fn free(&mut self, place: u64) {
        for page in 0..self.mapped[place as usize] {
            // SAFETY: only `write` uses it, for the other place.
            let _ = unsafe { unmap(self.space, self.address(place, page)) };
        }
        self.mapped[place as usize] = 0;
        // If the driver still has it, the pool takes it back later.
        let _ = self.pool.give_back(MARK + place);
    }

    /// Changes a part of one row of the picture. Nobody sees that before [`Self::draw`].
    pub fn write(&mut self, x: usize, y: usize, colors: &[Color]) {
        assert!(x + colors.len() <= self.width as usize && y < self.height as usize);
        let place = self.address(self.place, 0) as *mut Color;
        // SAFETY: the picture is mapped, and the pixels are in it. There are no references
        // to it, since the driver can read it.
        unsafe {
            place
                .add(y * self.width as usize + x)
                .copy_from_nonoverlapping(colors.as_ptr(), colors.len());
        }
    }

    /// Lets the screen show a resource that was handed over. Returns its number.
    pub fn take(&self, picture: Endpoint) -> Result<u32, gpu3d::Failure> {
        let [ticket, ..] = self.ask(EXPECT, [0; 4])?;
        gpu3d::take(picture, ticket).map(|(number, _)| number)
    }

    /// Shows such a resource instead of the picture, or what changed in it. Returns whether
    /// that worked.
    pub fn show(&mut self, number: u32, (width, height): (u32, u32), changed: Area) -> bool {
        let size = u64::from(width) << 32 | u64::from(height);
        let result = self.ask(SHOW, [number.into(), size, changed.to_word(), 0]);
        if result.is_ok() {
            self.shown = (width, height);
        }
        result.is_ok()
    }

    /// This program is done with such a resource. The screen shows it until there is something
    /// else.
    pub fn forget(&self, number: u32) {
        // If the driver restarted, it knows nothing about this.
        let _ = self.ask(FORGET, [number.into(), 0, 0, 0]);
    }

    /// Shows what changed. Returns whether that worked. If not, try again later, and
    /// [`Self::look`] says if there has to be a new picture first.
    pub fn draw(&mut self, areas: impl Iterator<Item = Area>) -> bool {
        let mut words = [Area::default(); 4];
        for (i, area) in areas.enumerate() {
            let place = &mut words[i.min(3)];
            *place = place.with(area);
        }
        // Everything from before must be in memory.
        core::sync::atomic::fence(core::sync::atomic::Ordering::SeqCst);
        self.ask(DRAW, words.map(Area::to_word)).is_ok()
    }
}
