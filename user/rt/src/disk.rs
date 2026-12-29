//! How to talk to the driver of a disk. It only moves blocks. What they mean is up
//! to the file service, which is the only one that gets to use it.

use crate::{
    Endpoint, Extra, Message,
    loader::add_tables,
    object::{delete, map},
};
use abi::{Error, FRAME_SIZE, access};

/// Returns how many blocks there are, or 0 without a disk. The second word is 1 if
/// nobody can write to it.
pub const INFO: u64 = 1;
/// Returns the frame that the calls below use.
pub const BUFFER: u64 = 2;
/// The word is the block that goes to the buffer.
pub const READ: u64 = 3;
/// The word is the block that the buffer goes to.
pub const WRITE: u64 = 4;
/// Returns once everything written so far stays, even without power.
pub const FLUSH: u64 = 5;

/// Reply labels.
pub const OK: u64 = 0;
pub const REFUSED: u64 = 1;
/// The disk couldn't do it.
pub const BROKEN: u64 = 2;

pub const BLOCK: usize = FRAME_SIZE as usize;

/// Only for tests: with argument 1, the driver crashes while it writes a block that
/// starts like this.
pub const CRASH: &[u8; 16] = b"crash the driver";

/// The disk or its driver doesn't work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Broken;

pub struct Disk {
    driver: Endpoint,
    buffer: *mut [u8; BLOCK],
    blocks: u64,
    read_only: bool,
}

impl Disk {
    /// Returns nothing if there is no disk.
    ///
    /// # Safety
    /// Nothing in this program may use the page at `address`, ever.
    pub unsafe fn connect(
        driver: Endpoint,
        space: u64,
        memory: u64,
        address: u64,
    ) -> Result<Option<Self>, Error> {
        let ask = |label| {
            let request = Message {
                label,
                ..Message::default()
            };
            let extra = Extra {
                send: None,
                accept: true,
            };
            driver.call_with(request, extra)
        };
        let [blocks, read_only, ..] = ask(INFO)?.message.words;
        if blocks == 0 {
            return Ok(None);
        }
        let frame = ask(BUFFER)?.capability.ok_or(Error::BadHandle)?;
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
        Ok(Some(Self {
            driver,
            buffer: address as *mut _,
            blocks,
            read_only: read_only != 0,
        }))
    }

    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    fn call(&self, label: u64, block: u64) -> Result<(), Broken> {
        let request = Message {
            label,
            words: [block, 0, 0, 0],
        };
        match self.driver.call(request) {
            Ok(Message { label: OK, .. }) => Ok(()),
            _ => Err(Broken),
        }
    }

    pub fn read(&mut self, block: u64, data: &mut [u8; BLOCK]) -> Result<(), Broken> {
        self.call(READ, block)?;
        // SAFETY: the page is mapped. Between calls, neither the driver nor the disk
        // touches it, and both are trusted.
        unsafe { self.buffer.copy_to_nonoverlapping(data, 1) };
        Ok(())
    }

    pub fn write(&mut self, block: u64, data: &[u8; BLOCK]) -> Result<(), Broken> {
        // SAFETY: as above.
        unsafe { self.buffer.copy_from_nonoverlapping(data, 1) };
        self.call(WRITE, block)
    }

    pub fn flush(&mut self) -> Result<(), Broken> {
        self.call(FLUSH, 0)
    }
}
