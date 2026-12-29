//! Pipes that also lead to the programs that this one starts.
//!
//! A pipe is a piece of memory that all of them share. At its start are how much went in
//! and out so far, and who holds which end. Whoever made the pipe clears the marks of
//! programs that ended, so that the others see the end of the data.
//!
//! Two notifications tell those who wait in other programs, and the maker has a third
//! one. A program that got a pipe, and waits for more than that, looks again and again.
//!
//! Only programs that can start others have these. For the rest, a pipe is a pair of
//! [`crate::sockets`].

use crate::{
    Local,
    descriptors::Open,
    events::{ERROR, HANG_UP, IN, OUT, wait_until_ready},
    files::Failure,
    heap, lock, news, signals,
};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use alloc::{rc::Rc, vec::Vec};
use core::{
    num::NonZeroU32,
    sync::atomic::{AtomicU8, AtomicU32, AtomicU64, Ordering::SeqCst},
};
use rt::{
    Notification,
    files::copy as copy_bytes,
    loader::add_tables,
    object::{copy, delete, make, make_region, map, reset, unmap},
    yield_now,
};

/// Nothing else in a program uses addresses from here on, up to [`MAX_PIPES`] times the
/// size of a pipe.
const START: u64 = 0x2c_0000_0000;
const MAX_PIPES: usize = 64;
const FRAMES: u64 = 2;
const SIZE: u64 = FRAMES * FRAME_SIZE;
const HEADER: usize = 256;
const ROOM: usize = SIZE as usize - HEADER;
const _: () = assert!(ROOM > WHOLE);
/// Up to this size, a write never mixes with those of others.
const WHOLE: usize = 4096;
/// Frames, notifications, and one that a region needs for itself.
const REGION: u64 = FRAMES + 2 + 1;

/// How long a program sleeps at most before it looks again, in milliseconds.
const CHECK_EVERY: u32 = 100;
/// The same if nothing wakes it.
pub const LOOK_EVERY: u64 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Read,
    Write,
}

/// What all programs share. They can write anything here at any time, so what it says is
/// checked before it leads anywhere.
#[repr(C)]
struct Header {
    /// How many bytes were written and read, ever.
    written: AtomicU64,
    read: AtomicU64,
    /// Who has each [`Side`], as bits.
    holders: [AtomicU64; 2],
    /// Which bits are taken. That of another program stays when it closes its end, up
    /// to when that program ends, so that nobody mixes it up with a later one.
    taken: [AtomicU64; 2],
    /// Who reads or writes right now, as the number of a bit plus one.
    busy: [AtomicU32; 2],
    /// Whether someone waits for data or room, or the maker for either.
    waits: [AtomicU32; 2],
    maker_waits: AtomicU32,
    /// Which bit gave each of them its own, plus one.
    parents: [[AtomicU8; 64]; 2],
}

const _: () = assert!(size_of::<Header>() <= HEADER);

/// The handles of the frames, of the notifications for data and room, and of the one
/// for the maker.
pub const HANDLES: usize = FRAMES as usize + 3;
const DATA: usize = FRAMES as usize;
const SPACE: usize = DATA + 1;
const MAKER: usize = DATA + 2;

pub struct Pipe {
    address: u64,
    handles: [u64; HANDLES],
    /// The memory it's made of, if this program made it.
    region: Option<u64>,
}

/// Those that this program made, as long as any program has them.
static MADE: Local<Vec<Rc<Pipe>>> = Local::new(Vec::new());
/// Memory for new ones.
static REGIONS: Local<Vec<u64>> = Local::new(Vec::new());
/// Which addresses are in use.
static PLACES: Local<[bool; MAX_PIPES]> = Local::new([false; MAX_PIPES]);

fn map_all(frames: &[u64]) -> Result<u64, Error> {
    let place = PLACES.with(|places| {
        let place = places.iter().position(|used| !used)?;
        places[place] = true;
        Some(place as u64)
    });
    let start = START + place.ok_or(Error::OutOfMemory)? * SIZE;
    let (space, memory) = heap::source();
    let mut result = Ok(());
    for (address, frame) in (start..).step_by(FRAME_SIZE as usize).zip(frames) {
        // SAFETY: nothing else uses the address, and all code here treats what is there
        // as shared.
        let map = || unsafe { map(space, *frame, address, access::READ_WRITE) };
        result = result.and_then(|()| match map() {
            Err(Error::NoPageTable) => add_tables(memory, space, address).and_then(|()| map()),
            result => result,
        });
    }
    if let Err(error) = result {
        unmap_all(start);
        return Err(error);
    }
    Ok(start)
}

fn unmap_all(start: u64) {
    let (space, _) = heap::source();
    for address in (start..start + SIZE).step_by(FRAME_SIZE as usize) {
        // SAFETY: only the pipe that is gone used it.
        let _ = unsafe { unmap(space, address) };
    }
    PLACES.with(|places| places[((start - START) / SIZE) as usize] = false);
}

impl Drop for Pipe {
    fn drop(&mut self) {
        unmap_all(self.address);
        for handle in self.handles {
            let _ = delete(handle);
        }
        if let Some(region) = self.region
            && reset(region).is_ok()
        {
            REGIONS.with(|regions| regions.push(region));
        }
    }
}

impl Pipe {
    fn new() -> Result<Rc<Self>, Error> {
        tidy();
        let (_, memory) = heap::source();
        let region = match REGIONS.with(Vec::pop) {
            Some(region) => region,
            None => make_region(memory, REGION)?,
        };
        let mut handles = [u64::MAX; HANDLES];
        let made = (|| {
            for frame in &mut handles[..DATA] {
                *frame = make(region, kind::FRAME)?;
            }
            handles[DATA] = make(region, kind::NOTIFICATION)?;
            handles[SPACE] = make(region, kind::NOTIFICATION)?;
            let news = news::notification()?;
            handles[MAKER] = copy(news.0, rights::SEND | rights::GRANT, news::PIPE)?;
            map_all(&handles[..DATA])
        })();
        match made {
            Ok(address) => {
                // New memory is all zeros, and so is an empty pipe.
                let pipe = Rc::new(Self {
                    address,
                    handles,
                    region: Some(region),
                });
                MADE.with(|made| made.push(pipe.clone()));
                Ok(pipe)
            }
            Err(error) => {
                for handle in handles.into_iter().filter(|handle| *handle != u64::MAX) {
                    let _ = delete(handle);
                }
                if reset(region).is_ok() {
                    REGIONS.with(|regions| regions.push(region));
                }
                Err(error)
            }
        }
    }

    fn header(&self) -> &Header {
        // SAFETY: it's mapped as long as this is there, and everything in it is atomic.
        unsafe { &*(self.address as *const Header) }
    }

    /// How many bytes are in there.
    fn length(&self) -> usize {
        let header = self.header();
        let read = header.read.load(SeqCst);
        let length = header.written.load(SeqCst).wrapping_sub(read);
        length.min(ROOM as u64) as usize
    }

    fn has_holders(&self, side: Side) -> bool {
        self.header().holders[side as usize].load(SeqCst) != 0
    }

    /// Marks one more program or open file as having this side.
    fn take(&self, side: Side, parent: Option<u8>) -> Result<u8, Failure> {
        let header = self.header();
        let taken = &header.taken[side as usize];
        loop {
            let before = taken.load(SeqCst);
            let bit = before.trailing_ones() as u8;
            if bit == 64 {
                return Err(Failure::TooManyOpen);
            }
            let after = before | 1 << bit;
            if taken
                .compare_exchange(before, after, SeqCst, SeqCst)
                .is_ok()
            {
                let parent = parent.map_or(0, |parent| parent + 1);
                header.parents[side as usize][bit as usize].store(parent, SeqCst);
                header.holders[side as usize].fetch_or(1 << bit, SeqCst);
                return Ok(bit);
            }
        }
    }

    /// Takes back the mark of a program that ended, and of all that got it from there.
    pub fn release(&self, side: Side, bit: u8) {
        let header = self.header();
        let mut gone = 1_u64 << bit;
        // Those that got it from one of these can have any number.
        for _ in 0..64 {
            let before = gone;
            for (i, parent) in header.parents[side as usize].iter().enumerate() {
                let parent = parent.load(SeqCst);
                let holds = header.taken[side as usize].load(SeqCst) & 1 << i != 0;
                if holds && (1..=64).contains(&parent) && gone & 1 << (parent - 1) != 0 {
                    gone |= 1 << i;
                }
            }
            if gone == before {
                break;
            }
        }
        for i in (0..64).filter(|i| gone & 1 << i != 0) {
            header.parents[side as usize][i].store(0, SeqCst);
            // It may have ended in the middle.
            let _ = header.busy[side as usize].compare_exchange(i as u32 + 1, 0, SeqCst, SeqCst);
        }
        header.holders[side as usize].fetch_and(!gone, SeqCst);
        header.taken[side as usize].fetch_and(!gone, SeqCst);
        self.tell(Side::Read);
        self.tell(Side::Write);
    }

    /// Wakes those who wait on this side.
    fn tell(&self, side: Side) {
        let header = self.header();
        if header.waits[side as usize].swap(0, SeqCst) != 0 {
            let _ = Notification(self.handles[DATA + side as usize]).notify();
        }
        if header.maker_waits.swap(0, SeqCst) != 0 {
            let _ = Notification(self.handles[MAKER]).notify();
        }
    }

    /// Runs `f` while nobody else reads, or nobody else writes.
    fn alone<R>(&self, side: Side, bit: u8, f: impl FnOnce() -> R) -> R {
        let busy = &self.header().busy[side as usize];
        while busy
            .compare_exchange(0, u32::from(bit) + 1, SeqCst, SeqCst)
            .is_err()
        {
            // It only takes a moment.
            yield_now();
        }
        let result = f();
        busy.store(0, SeqCst);
        result
    }

    /// Copies between the pipe and somewhere else, in up to two parts. `copy` gets a
    /// place in the pipe, where that part starts, and its length.
    fn parts(&self, position: u64, length: usize, copy: impl Fn(*mut u8, usize, usize)) {
        let start = (position % ROOM as u64) as usize;
        let first = length.min(ROOM - start);
        let data = (self.address as usize + HEADER) as *mut u8;
        copy(data.wrapping_add(start), 0, first);
        copy(data, first, length - first);
    }
}

/// Frees the pipes that no program has any more.
fn tidy() {
    let gone: Vec<_> = MADE.with(|made| {
        let is_gone = |pipe: &mut Rc<Pipe>| {
            !pipe.has_holders(Side::Read)
                && !pipe.has_holders(Side::Write)
                && Rc::strong_count(pipe) == 1
        };
        made.extract_if(.., is_gone).collect()
    });
    drop(gone);
}

/// One end, as something that is open.
pub struct End {
    pub pipe: Rc<Pipe>,
    pub side: Side,
    bit: u8,
    /// Whether this is from the program that started this one.
    is_lent: bool,
}

impl Drop for End {
    fn drop(&mut self) {
        let header = self.pipe.header();
        if self.is_lent {
            header.holders[self.side as usize].fetch_and(!(1 << self.bit), SeqCst);
            self.pipe.tell(Side::Read);
            self.pipe.tell(Side::Write);
            return;
        }
        // Programs that got it from here keep it.
        for parent in &header.parents[self.side as usize] {
            let _ = parent.compare_exchange(self.bit + 1, 0, SeqCst, SeqCst);
        }
        self.pipe.release(self.side, self.bit);
    }
}

/// Whether this program makes such pipes. Only those that can start others need them.
pub fn are_shared() -> bool {
    crate::processes::can_start()
}

/// Makes a pipe, and returns where to read and where to write.
pub fn make_pipe() -> Result<[End; 2], Failure> {
    let pipe = Pipe::new().map_err(|_| Failure::TooManyOpen)?;
    let end = |side| {
        let bit = pipe.take(side, None)?;
        let pipe = pipe.clone();
        Ok::<_, Failure>(End {
            pipe,
            side,
            bit,
            is_lent: false,
        })
    };
    Ok([end(Side::Read)?, end(Side::Write)?])
}

impl End {
    /// Marks another program as having this end too. It needs the handles, and this
    /// number.
    pub fn share(&self) -> Result<(&[u64; HANDLES], u8), Failure> {
        let bit = self.pipe.take(self.side, Some(self.bit))?;
        Ok((&self.pipe.handles, bit))
    }

    /// The other side of [`Self::share`].
    pub fn adopt(side: Side, bit: u8, handles: [u64; HANDLES]) -> Result<Self, Error> {
        let address = map_all(&handles[..DATA])?;
        let pipe = Rc::new(Pipe {
            address,
            handles,
            region: None,
        });
        Ok(Self {
            pipe,
            side,
            bit: bit.min(63),
            is_lent: true,
        })
    }

    pub fn ready(&self) -> u32 {
        let header = self.pipe.header();
        // First this, so that nothing gets lost in between.
        if self.pipe.region.is_some() {
            header.maker_waits.store(1, SeqCst);
        }
        match self.side {
            Side::Read => {
                let ends = !self.pipe.has_holders(Side::Write);
                (if self.pipe.length() > 0 { IN } else { 0 }) | (if ends { HANG_UP } else { 0 })
            }
            Side::Write => {
                if !self.pipe.has_holders(Side::Read) {
                    OUT | ERROR
                } else if ROOM - self.pipe.length() >= WHOLE {
                    OUT
                } else {
                    0
                }
            }
        }
    }

    /// How many bytes were written and not read yet.
    pub fn waiting(&self) -> usize {
        self.pipe.length()
    }

    /// Whether something wakes this program when [`Self::ready`] changes.
    pub fn wakes(&self) -> bool {
        self.pipe.region.is_some()
    }

    /// Waits until the other side did something. `is_ready` says whether that's needed.
    fn wait(&self, open: &Open, is_ready: impl Fn() -> bool) -> Result<(), Failure> {
        if open.is_impatient.get() {
            return Err(Failure::TryAgain);
        }
        if lock::is_on() || self.wakes() {
            let events = match self.side {
                Side::Read => IN,
                Side::Write => OUT,
            };
            return wait_until_ready(open, events);
        }
        let side = self.side as usize;
        self.pipe.header().waits[side].store(1, SeqCst);
        if !is_ready() {
            let news = Notification(self.pipe.handles[DATA + side]);
            // Too late is fine, since the caller looks again.
            let _ = news.wait_for(NonZeroU32::new(CHECK_EVERY).expect("it's at least 1"));
        }
        Ok(())
    }

    pub fn read(&self, open: &Open, to: &mut [u8]) -> Result<usize, Failure> {
        let pipe = &*self.pipe;
        loop {
            let ends = !pipe.has_holders(Side::Write);
            let count = pipe.alone(Side::Read, self.bit, || {
                let count = pipe.length().min(to.len());
                let position = pipe.header().read.load(SeqCst);
                let to = to.as_mut_ptr();
                pipe.parts(position, count, |from, start, length| {
                    // SAFETY: both have room for that part.
                    unsafe { copy_bytes(from, to.add(start), length) }
                });
                let after = position.wrapping_add(count as u64);
                pipe.header().read.store(after, SeqCst);
                count
            });
            if count > 0 {
                pipe.tell(Side::Write);
                return Ok(count);
            }
            if ends {
                return Ok(0);
            }
            self.wait(open, || pipe.length() > 0 || !pipe.has_holders(Side::Write))?;
        }
    }

    /// Writes everything, unless it isn't supposed to wait.
    pub fn write(&self, open: &Open, from: &[u8]) -> Result<usize, Failure> {
        let pipe = &*self.pipe;
        let least = if from.len() <= WHOLE { from.len() } else { 1 };
        let mut done = 0;
        while done < from.len() {
            if !pipe.has_holders(Side::Read) {
                signals::deliver(signals::SIGPIPE);
                return Err(Failure::Disconnected);
            }
            let rest = &from[done..];
            let least = least.min(rest.len());
            let count = pipe.alone(Side::Write, self.bit, || {
                let room = ROOM - pipe.length();
                let count = if room < least {
                    0
                } else {
                    room.min(rest.len())
                };
                let position = pipe.header().written.load(SeqCst);
                pipe.parts(position, count, |to, start, length| {
                    // SAFETY: both have that part.
                    unsafe { copy_bytes(rest.as_ptr().add(start), to, length) }
                });
                let after = position.wrapping_add(count as u64);
                pipe.header().written.store(after, SeqCst);
                count
            });
            done += count;
            if count > 0 {
                pipe.tell(Side::Read);
            } else if done > 0 && open.is_impatient.get() {
                break;
            } else {
                self.wait(open, || {
                    ROOM - pipe.length() >= least || !pipe.has_holders(Side::Read)
                })?;
            }
        }
        Ok(done)
    }
}
