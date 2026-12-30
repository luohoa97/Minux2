//! How to talk to the driver of a disk. It only moves blocks. What they mean is up
//! to the file service, and to the one that updates the system.

use crate::{
    Endpoint, Extra, Message,
    loader::add_tables,
    object::{delete, map},
};
use abi::{Error, FRAME_SIZE, access};
use core::ops::Range;

/// Returns how many blocks there are, or 0 without a disk. The second word is 1 if
/// nobody can write to it. The third is how many pages the buffer has, at least 1 and at most
/// [`PAGES`].
pub const INFO: u64 = 1;
/// Returns the frame of the page with this number in the buffer.
pub const BUFFER: u64 = 2;
/// The words are a block, how many to read from there on, and the page of the buffer where the
/// first goes. The others follow. The fourth word is 0, or [`GO_ON`].
pub const READ: u64 = 3;
/// The same words, to write what is in those pages.
pub const WRITE: u64 = 4;
/// Returns once everything written so far stays, even without power. It fails if a write did
/// that nobody asked about.
pub const FLUSH: u64 = 5;
/// Returns how the request went that started at this page of the buffer, once it's done. That
/// works once for each request.
pub const WAIT: u64 = 6;

/// Don't wait for the disk. Until [`WAIT`] returns, nobody may touch those pages. Requests can
/// overtake each other, unless they're about the same blocks and one of them writes.
pub const GO_ON: u64 = 1;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
/// The disk couldn't do it.
pub const BROKEN: u64 = 2;

pub const BLOCK: usize = FRAME_SIZE as usize;
/// The first page is for single blocks, and the others are for [`WINDOWS`].
pub const PAGES: usize = 1 + WINDOWS * WINDOW;
/// How many requests with many blocks there can be at the same time, and how many blocks each
/// one has.
const WINDOWS: usize = 12;
const WINDOW: usize = 32;
/// How many windows to read ahead of someone who reads one block after the other.
const AHEAD: u64 = 4;

/// Only for tests: with argument 1, the driver crashes while it writes a block that
/// starts like this.
pub const CRASH: &[u8; 16] = b"crash the driver";

/// The disk or its driver doesn't work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

/// A part of the buffer.
#[derive(Clone, Default)]
struct Window {
    /// What is in there, or will be once the disk is done.
    blocks: Range<u64>,
    /// The disk may still use the pages.
    pending: bool,
    /// Whether someone read from it, and not only ahead.
    wanted: bool,
    /// When it was last used.
    used: u64,
}

/// A disk takes about as long for one block as for many in a row, and does many requests at
/// the same time. So this reads the blocks around a wanted one too, further ahead once someone
/// reads on, and writes many at once.
pub struct Disk {
    driver: Endpoint,
    buffer: *mut [u8; BLOCK],
    blocks: u64,
    read_only: bool,
    windows: [Window; WINDOWS],
    /// How many of them have pages.
    count: usize,
    uses: u64,
    /// The last block that it read alone.
    last: Option<u64>,
}

impl Disk {
    /// Returns nothing if there is no disk.
    ///
    /// # Safety
    /// Nothing in this program may use the [`PAGES`] pages from `address` on, ever.
    pub unsafe fn connect(
        driver: Endpoint,
        space: u64,
        memory: u64,
        address: u64,
    ) -> Result<Option<Self>, Error> {
        let ask = |label, page| {
            let request = Message {
                label,
                words: [page, 0, 0, 0],
            };
            let extra = Extra {
                send: None,
                accept: true,
            };
            driver.call_with(request, extra)
        };
        let [blocks, read_only, pages, _] = ask(INFO, 0)?.message.words;
        if blocks == 0 {
            return Ok(None);
        }
        let pages = pages.clamp(1, PAGES as u64);
        for page in 0..pages {
            let frame = ask(BUFFER, page)?.capability.ok_or(Error::BadHandle)?;
            let address = address + page * FRAME_SIZE;
            // SAFETY: the caller promises that nothing uses it.
            let map = || unsafe { map(space, frame, address, access::READ_WRITE) };
            match map() {
                Err(Error::NoPageTable) => {
                    add_tables(memory, space, address)?;
                    map()?;
                }
                result => result?,
            }
            delete(frame)?;
        }
        Ok(Some(Self {
            driver,
            buffer: address as *mut _,
            blocks,
            read_only: read_only != 0,
            windows: Default::default(),
            count: (pages as usize - 1) / WINDOW,
            uses: 0,
            last: None,
        }))
    }

    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn call(&self, label: u64, words: [u64; 4]) -> Result<(), Broken> {
        match self.driver.call(Message { label, words }) {
            Ok(Message { label: OK, .. }) => Ok(()),
            _ => Err(Broken),
        }
    }

    /// The first page of a window.
    fn page(window: usize) -> usize {
        1 + window * WINDOW
    }

    fn find(&self, block: u64) -> Option<usize> {
        let mut windows = self.windows.iter();
        windows.position(|window| window.blocks.contains(&block))
    }

    /// The window that nobody used for the longest time. There must be one.
    fn oldest(&self) -> usize {
        let windows = self.windows[..self.count].iter().enumerate();
        windows.min_by_key(|(_, window)| window.used).unwrap().0
    }

    fn use_window(&mut self, i: usize) {
        self.uses += 1;
        self.windows[i].used = self.uses;
    }

    /// Waits until the disk is done with a window. If it failed, nothing is in there.
    fn settle(&mut self, i: usize) -> Result<(), Broken> {
        if core::mem::take(&mut self.windows[i].pending) {
            let result = self.call(WAIT, [Self::page(i) as u64, 0, 0, 0]);
            if result.is_err() {
                self.windows[i].blocks = 0..0;
            }
            result?;
        }
        Ok(())
    }

    /// Lets the disk read the window with a block, without waiting for it. The old contents of
    /// the window can still be on their way: then the driver waits for those first.
    fn start_reading(&mut self, block: u64) -> Option<usize> {
        let start = block - block % WINDOW as u64;
        let blocks = start..self.blocks.min(start + WINDOW as u64);
        let i = self.oldest();
        let page = Self::page(i) as u64;
        self.windows[i].blocks = 0..0;
        let count = blocks.end - blocks.start;
        self.call(READ, [start, count, page, GO_ON]).ok()?;
        self.windows[i] = Window {
            blocks,
            pending: true,
            ..Window::default()
        };
        self.use_window(i);
        Some(i)
    }

    /// The window with a block, if it's worth having one.
    fn window(&mut self, block: u64) -> Option<usize> {
        let found = self.find(block);
        if found.is_none() && self.count < 4 {
            // With so few, one that nobody reads on from costs more than it helps.
            let reads_on = self.last.is_some_and(|last| block == last + 1);
            if self.count == 0 || !reads_on {
                return None;
            }
        }
        let i = match found {
            Some(i) => i,
            None if block < self.blocks => self.start_reading(block)?,
            None => return None,
        };
        self.use_window(i);
        if !core::mem::replace(&mut self.windows[i].wanted, true) {
            let start = self.windows[i].blocks.start;
            let before = start.checked_sub(1).and_then(|before| self.find(before));
            if before.is_some_and(|before| self.windows[before].wanted) {
                self.read_ahead(start);
            }
        }
        self.settle(i).ok()?;
        self.last = Some(block);
        Some(i)
    }

    fn read_ahead(&mut self, start: u64) {
        let most = AHEAD.min(self.count as u64 / 2);
        for next in (1..=most).map(|i| start + i * WINDOW as u64) {
            if next < self.blocks && self.find(next).is_none() {
                self.start_reading(next);
            }
        }
    }

    pub fn read(&mut self, block: u64, data: &mut [u8; BLOCK]) -> Result<(), Broken> {
        let page = match self.window(block) {
            Some(i) => Self::page(i) + (block - self.windows[i].blocks.start) as usize,
            None => {
                // Also if another one in the window is broken, because this one may be fine.
                self.call(READ, [block, 1, 0, 0])?;
                self.last = Some(block);
                0
            }
        };
        // SAFETY: all pages are mapped. The disk is done with this one, and both it and the
        // driver are trusted.
        unsafe { self.buffer.add(page).copy_to_nonoverlapping(data, 1) };
        Ok(())
    }

    /// Forgets what it read of a block, because that changes.
    fn forget(&mut self, block: u64) {
        while let Some(i) = self.find(block) {
            self.windows[i].blocks = 0..0;
        }
    }

    pub fn write(&mut self, block: u64, data: &[u8; BLOCK]) -> Result<(), Broken> {
        self.forget(block);
        // SAFETY: all pages are mapped, and the disk only has the first one during a call.
        unsafe { self.buffer.copy_from_nonoverlapping(data, 1) };
        self.call(WRITE, [block, 1, 0, 0])
    }

    /// Writes many blocks, in any order. This is quick if those that are next to each other on
    /// the disk also come one after the other. Each may only come once. If it fails, any of them
    /// can be on the disk.
    pub fn write_many<'b>(
        &mut self,
        blocks: impl Iterator<Item = (u64, &'b [u8; BLOCK])>,
    ) -> Result<(), Broken> {
        if self.count == 0 {
            for (block, data) in blocks {
                self.write(block, data)?;
            }
            return Ok(());
        }
        let mut result = Ok(());
        // A bit for each window that is being written.
        let mut writing = 0u32;
        // The window that isn't full yet, and what goes there.
        let mut run: Option<(usize, Range<u64>)> = None;
        for (block, data) in blocks {
            self.forget(block);
            let fits = |(_, run): &(usize, Range<u64>)| {
                run.end == block && run.end - run.start < WINDOW as u64
            };
            let (i, places) = match run.take() {
                Some(run) if fits(&run) => run,
                full => {
                    if let Some(full) = full {
                        result = result.and(self.start_writing(full, &mut writing));
                    }
                    let i = self.oldest();
                    // The disk mustn't touch the pages any more, whatever it did there.
                    let settled = self.settle(i);
                    if writing & 1 << i != 0 {
                        result = result.and(settled);
                    }
                    self.windows[i].blocks = 0..0;
                    self.use_window(i);
                    (i, block..block)
                }
            };
            let page = Self::page(i) + (block - places.start) as usize;
            // SAFETY: all pages are mapped, and the disk is done with this window.
            unsafe { self.buffer.add(page).copy_from_nonoverlapping(data, 1) };
            run = Some((i, places.start..block + 1));
        }
        if let Some(run) = run {
            result = result.and(self.start_writing(run, &mut writing));
        }
        for i in (0..self.count).filter(|i| writing & 1 << i != 0) {
            result = result.and(self.settle(i));
        }
        result
    }

    fn start_writing(
        &mut self,
        (i, blocks): (usize, Range<u64>),
        writing: &mut u32,
    ) -> Result<(), Broken> {
        *writing &= !(1 << i);
        let page = Self::page(i) as u64;
        let count = blocks.end - blocks.start;
        self.call(WRITE, [blocks.start, count, page, GO_ON])?;
        self.windows[i].pending = true;
        *writing |= 1 << i;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<(), Broken> {
        self.call(FLUSH, [0; 4])
    }
}
