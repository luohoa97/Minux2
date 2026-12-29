//! The disk, through its driver.

use crate::{LOG, MEMORY, SPACE};
use ext2::{Block, Broken, Disk, Ext2, Slot};
use rt::{disk, names::look_up};

/// Where the page shared with the driver goes. Nothing else in this program uses
/// addresses like that.
const BUFFER: u64 = 0x50_0000_0000;

/// How many blocks to keep in memory. That's 1 MB.
const SLOTS: usize = 256;

pub struct DiskDriver(disk::Disk);

impl Disk for DiskDriver {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        self.0.read(block.into(), data).map_err(|_| Broken)
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        self.0.write(block.into(), data).map_err(|_| Broken)
    }

    fn flush(&mut self) -> Result<(), Broken> {
        self.0.flush().map_err(|_| Broken)
    }
}

/// Finds the disk and what is on it. One that this doesn't know stays as it is. Call
/// this only once.
pub fn open() -> Option<Ext2<'static, DiskDriver>> {
    // Init's service list doesn't always have the driver.
    let driver = look_up("disk").ok()?;
    // SAFETY: nothing else uses this address, and this runs only once.
    let disk = match unsafe { disk::Disk::connect(driver, SPACE, MEMORY, BUFFER) } {
        Ok(Some(disk)) => disk,
        Ok(None) => {
            let _ = LOG.line(format_args!("files: there is no disk, so /var won't last"));
            return None;
        }
        Err(error) => {
            let _ = LOG.line(format_args!("files: no answer from the disk: {error:?}"));
            return None;
        }
    };
    static mut CACHE: [Slot; SLOTS] = [Slot::EMPTY; SLOTS];
    let slots = &raw mut CACHE;
    // SAFETY: this runs only once, and nothing else uses them.
    let slots = unsafe { &mut *slots };
    let blocks = disk.blocks().try_into().unwrap_or(u32::MAX);
    match Ext2::open(DiskDriver(disk), blocks, slots) {
        Ok(fs) => {
            if !fs.was_clean() {
                let _ = LOG.line(format_args!(
                    "files: the disk was in use when Minux stopped. e2fsck can tidy it up"
                ));
            }
            Some(fs)
        }
        Err(problem) => {
            let _ = LOG.line(format_args!(
                "files: can't use the disk, so /var won't last: {problem:?}"
            ));
            None
        }
    }
}
