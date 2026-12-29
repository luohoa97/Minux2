//! How to talk to the driver of a disk. It only moves blocks. What they mean is up
//! to the file service, which is the only one that gets to use it.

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
/// first goes. The others follow.
pub const READ: u64 = 3;
/// The word is the block that the buffer's first page goes to.
pub const WRITE: u64 = 4;
/// Returns once everything written so far stays, even without power.
pub const FLUSH: u64 = 5;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
/// The disk couldn't do it.
pub const BROKEN: u64 = 2;

pub const BLOCK: usize = FRAME_SIZE as usize;
/// The first page is for single blocks, and the others for those read ahead.
pub const PAGES: usize = 33;

/// Only for tests: with argument 1, the driver crashes while it writes a block that
/// starts like this.
pub const CRASH: &[u8; 16] = b"crash the driver";

/// The disk or its driver doesn't work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

/// A disk takes about as long for one block as for many in a row, and those of a file mostly
/// are in a row. So this reads ahead once someone reads two such blocks.
pub struct Disk {
    driver: Endpoint,
    buffer: *mut [u8; BLOCK],
    blocks: u64,
    read_only: bool,
    /// How many blocks it can read ahead.
    room: u64,
    /// Those that it read ahead last, in the buffer from its second page on.
    ahead: Range<u64>,
    /// The last one that it read alone.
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
            room: pages - 1,
            ahead: 0..0,
            last: None,
        }))
    }

    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn call(&self, label: u64, block: u64, count: u64, page: u64) -> Result<(), Broken> {
        let request = Message {
            label,
            words: [block, count, page, 0],
        };
        match self.driver.call(request) {
            Ok(Message { label: OK, .. }) => Ok(()),
            _ => Err(Broken),
        }
    }

    pub fn read(&mut self, block: u64, data: &mut [u8; BLOCK]) -> Result<(), Broken> {
        if !self.ahead.contains(&block) {
            let count = self.how_many(block);
            self.ahead = 0..0;
            if count > 0 && self.call(READ, block, count, 1).is_ok() {
                self.ahead = block..block + count;
            } else {
                // Also if one of the others is broken, because this one may be fine.
                self.call(READ, block, 1, 0)?;
                self.last = Some(block);
            }
        }
        let page = match self.ahead.contains(&block) {
            true => 1 + (block - self.ahead.start) as usize,
            false => 0,
        };
        // SAFETY: all pages are mapped. Between calls, neither the driver nor the disk
        // touches them, and both are trusted.
        unsafe { self.buffer.add(page).copy_to_nonoverlapping(data, 1) };
        Ok(())
    }

    /// How many blocks to read ahead from this one on, or 0 for only itself. It starts with a
    /// few, because most files are small.
    fn how_many(&self, block: u64) -> u64 {
        const FIRST: u64 = 4;
        let old = self.ahead.end - self.ahead.start;
        let wanted = if old > 0 && block == self.ahead.end {
            2 * old
        } else if self.last.is_some_and(|last| block == last + 1) {
            FIRST
        } else {
            0
        };
        wanted.min(self.room).min(self.blocks.saturating_sub(block))
    }

    pub fn write(&mut self, block: u64, data: &[u8; BLOCK]) -> Result<(), Broken> {
        if self.ahead.contains(&block) {
            self.ahead = 0..0;
        }
        // SAFETY: as above.
        unsafe { self.buffer.copy_from_nonoverlapping(data, 1) };
        self.call(WRITE, block, 1, 0)
    }

    pub fn flush(&mut self) -> Result<(), Broken> {
        self.call(FLUSH, 0, 0, 0)
    }
}
