//! The disks, through their drivers.

use crate::{LOG, MEMORY, SPACE};
use ext2::{Block, Broken, Disk, Ext2, Problem, Slot, read_name};
use rt::{disk, names::look_up};
use store::{LABEL, Store};

/// Where to find the drivers. Init's service list doesn't always have them, and which one
/// has which disk is up to the computer.
const ROLES: [&str; 2] = ["disk", "disk-2"];

/// Where the pages shared with the drivers go. Nothing else in this program uses
/// addresses like that.
const BUFFERS: u64 = 0x50_0000_0000;

/// How many blocks of the disk with `/var` to keep in memory. That's 1 MB.
const SLOTS: usize = 256;
/// The same for the store, before and after checking them.
const STORE_SLOTS: usize = 96;
const CHECKED_SLOTS: usize = 64;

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

/// What is on the disks.
pub struct Disks {
    pub var: Option<Ext2<'static, DiskDriver>>,
    pub usr: Option<Store<'static, DiskDriver>>,
}

/// Finds the disks, and what is on them. One that this doesn't know stays as it is. Call
/// this only once.
pub fn open() -> Disks {
    static mut VAR: [Slot; SLOTS] = [Slot::EMPTY; SLOTS];
    static mut USR: [Slot; STORE_SLOTS] = [Slot::EMPTY; STORE_SLOTS];
    static mut CHECKED: [store::Slot; CHECKED_SLOTS] = [store::Slot::EMPTY; CHECKED_SLOTS];
    let slots = (&raw mut VAR, &raw mut USR, &raw mut CHECKED);
    // SAFETY: this runs only once, and nothing else uses them.
    let slots = unsafe { (&mut *slots.0, &mut *slots.1, &mut *slots.2) };

    let (mut var, mut usr) = (None, None);
    for (role, buffer) in ROLES.into_iter().zip((BUFFERS..).step_by(1 << 21)) {
        // SAFETY: each has its own address, and this runs only once.
        let Some(mut disk) = (unsafe { connect(role, buffer) }) else {
            continue;
        };
        let name = read_name(&mut disk).unwrap_or_default();
        let is_store = name.strip_prefix(LABEL.as_bytes());
        let place = match is_store.is_some_and(|rest| rest.iter().all(|b| *b == 0)) {
            true => &mut usr,
            false => &mut var,
        };
        place.get_or_insert(disk);
    }
    if var.is_none() {
        let _ = LOG.line(format_args!("files: there is no disk, so /var won't last"));
    }
    let var = var.and_then(|disk| match disk.0.is_read_only() {
        true => {
            let _ = LOG.line(format_args!(
                "files: nobody can write to the disk, so /var won't last"
            ));
            None
        }
        false => open_ext2(disk, slots.0, "/var won't last"),
    });
    if var.as_ref().is_some_and(|var| !var.was_clean()) {
        let _ = LOG.line(format_args!(
            "files: the disk was in use when Minux stopped. e2fsck can tidy it up"
        ));
    }
    let usr = usr.and_then(|disk| open_ext2(disk, slots.1, "/usr is empty"));
    Disks {
        var,
        usr: usr.map(|usr| Store::new(usr, slots.2)),
    }
}

/// # Safety
/// Nothing else may use the address, ever.
unsafe fn connect(role: &str, buffer: u64) -> Option<DiskDriver> {
    let driver = look_up(role).ok()?;
    // SAFETY: the caller guarantees it.
    match unsafe { disk::Disk::connect(driver, SPACE, MEMORY, buffer) } {
        Ok(disk) => disk.map(DiskDriver),
        Err(error) => {
            let _ = LOG.line(format_args!("files: no answer from {role}: {error:?}"));
            None
        }
    }
}

fn open_ext2(
    disk: DiskDriver,
    slots: &'static mut [Slot],
    otherwise: &str,
) -> Option<Ext2<'static, DiskDriver>> {
    let blocks = disk.0.blocks().try_into().unwrap_or(u32::MAX);
    let opened = Ext2::open(disk, blocks, slots);
    let failed = |problem: &Problem| {
        let _ = LOG.line(format_args!(
            "files: can't use the disk, so {otherwise}: {problem:?}"
        ));
    };
    opened.inspect_err(failed).ok()
}
