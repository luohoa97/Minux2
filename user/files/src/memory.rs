//! Memory for the contents of files.

use crate::{MEMORY, SPACE};
use abi::{Error, access, kind};
use files_core::content::{Memory, PAGE};
use rt::{
    loader::add_tables,
    object::{delete, make, map},
};

/// Nothing else in this program uses addresses from here on, up to where the image is.
pub const START: u64 = 0x20_0000_0000;
const MAX_PAGES: u64 = (crate::IMAGE_START - START) / PAGE as u64;

/// Pages, one after the other from [`START`] on.
pub struct Heap {
    count: u32,
}

impl Heap {
    /// There must be only one.
    pub fn new() -> Self {
        Self { count: 0 }
    }

    fn address(&self, number: u32) -> *mut [u8; PAGE] {
        assert!(number != 0 && number <= self.count);
        (START + (u64::from(number) - 1) * PAGE as u64) as *mut _
    }
}

fn map_new(address: u64) -> Result<(), Error> {
    let frame = make(MEMORY, kind::FRAME)?;
    // SAFETY: nothing uses this address yet.
    let map = || unsafe { map(SPACE, frame, address, access::READ_WRITE) };
    let result = match map() {
        Err(Error::NoPageTable) => add_tables(MEMORY, SPACE, address).and_then(|()| map()),
        result => result,
    };
    delete(frame)?;
    result
}

impl Memory for Heap {
    fn add(&mut self) -> bool {
        let count = u64::from(self.count);
        let added = count < MAX_PAGES && map_new(START + count * PAGE as u64).is_ok();
        self.count += u32::from(added);
        added
    }

    fn page(&self, number: u32) -> &[u8; PAGE] {
        // SAFETY: it's mapped, and only this heap uses it.
        unsafe { &*self.address(number) }
    }

    fn page_mut(&mut self, number: u32) -> &mut [u8; PAGE] {
        // SAFETY: as above, and nobody else can borrow it meanwhile.
        unsafe { &mut *self.address(number) }
    }
}
