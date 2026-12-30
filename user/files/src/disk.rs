//! The disks, through their drivers.

use crate::{LOG, MEMORY, SPACE};
use ext2::{BLOCK, Block, Broken, Disk, Ext2, Problem, Room, Slot, read_name};
use homes::{Container, file::File};
use rt::{date_at_boot, disk, files::Files, names::look_up};
use store::{LABEL, Store, find_partition};

/// Where to find the drivers. Init's service list doesn't always have them, and which one
/// has which disk is up to the computer.
const ROLES: [&str; 2] = ["disk", "disk-2"];

/// Where the pages shared with the drivers go. Nothing else in this program uses
/// addresses like that. Each has room for 2 MB.
const BUFFERS: u64 = 0x50_0000_0000;

const _: () = assert!(disk::PAGES * BLOCK <= 1 << 21);

/// How many blocks of the disk with `/var` or a home to keep in memory. That's 1 MB.
const SLOTS: usize = 256;
/// The same for the store, before and after checking them.
const STORE_SLOTS: usize = 96;
const CHECKED_SLOTS: usize = 64;

/// A disk of the computer.
pub struct DiskDriver {
    disk: disk::Disk,
    /// Which part of the disk this is about, in blocks.
    start: u32,
    count: u32,
}

impl DiskDriver {
    fn place(&self, block: u32) -> Result<u64, Broken> {
        match block < self.count {
            true => Ok(u64::from(self.start) + u64::from(block)),
            false => Err(Broken),
        }
    }
}

impl Disk for DiskDriver {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        let place = self.place(block)?;
        self.disk.read(place, data).map_err(|_| Broken)
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        let place = self.place(block)?;
        self.disk.write(place, data).map_err(|_| Broken)
    }

    fn write_many(
        &mut self,
        blocks: &mut dyn Iterator<Item = (u32, &Block)>,
    ) -> Result<(), Broken> {
        let (start, count) = (u64::from(self.start), self.count);
        let mut is_outside = false;
        let blocks = blocks.map_while(|(block, data)| {
            is_outside |= block >= count;
            (!is_outside).then_some((start + u64::from(block), data))
        });
        let result = self.disk.write_many(blocks);
        match is_outside {
            true => Err(Broken),
            false => result.map_err(|_| Broken),
        }
    }

    fn flush(&mut self) -> Result<(), Broken> {
        self.disk.flush().map_err(|_| Broken)
    }
}

/// Where files are.
pub enum AnyDisk {
    Driver(DiskDriver),
    Home(Container<File<Files>>),
}

impl Disk for AnyDisk {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        match self {
            Self::Driver(disk) => disk.read(block, data),
            Self::Home(disk) => disk.read(block, data),
        }
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        match self {
            Self::Driver(disk) => disk.write(block, data),
            Self::Home(disk) => disk.write(block, data),
        }
    }

    fn write_many(
        &mut self,
        blocks: &mut dyn Iterator<Item = (u32, &Block)>,
    ) -> Result<(), Broken> {
        match self {
            Self::Driver(disk) => disk.write_many(blocks),
            Self::Home(disk) => disk.write_many(blocks),
        }
    }

    fn flush(&mut self) -> Result<(), Broken> {
        match self {
            Self::Driver(disk) => disk.flush(),
            Self::Home(disk) => disk.flush(),
        }
    }

    fn prepare(&mut self, block: u32) -> Result<Room, Broken> {
        match self {
            Self::Driver(disk) => disk.prepare(block),
            Self::Home(disk) => disk.prepare(block),
        }
    }
}

/// What is on the disks.
pub struct Disks {
    pub var: Option<Ext2<'static, AnyDisk>>,
    pub usr: Option<Store<'static, AnyDisk>>,
}

/// The place for those blocks.
///
/// # Safety
/// Call this only once.
pub unsafe fn slots() -> &'static mut [Slot] {
    static mut ALL: [Slot; SLOTS] = [Slot::EMPTY; SLOTS];
    // SAFETY: the caller guarantees that this is the only reference.
    unsafe { &mut *(&raw mut ALL) }
}

/// Finds the disks, and what is on them. One that this doesn't know stays as it is. Call
/// this only once.
pub fn open() -> Disks {
    static mut USR: [Slot; STORE_SLOTS] = [Slot::EMPTY; STORE_SLOTS];
    static mut CHECKED: [store::Slot; CHECKED_SLOTS] = [store::Slot::EMPTY; CHECKED_SLOTS];
    // SAFETY: a process opens either the disks or a home, and only once.
    let var_slots = unsafe { slots() };
    let slots = (&raw mut USR, &raw mut CHECKED);
    // SAFETY: this runs only once, and nothing else uses them.
    let slots = unsafe { (&mut *slots.0, &mut *slots.1) };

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
    let mut var = var.and_then(|disk| match disk.disk.is_read_only() {
        true => {
            let _ = LOG.line(format_args!(
                "files: nobody can write to the disk, so /var won't last"
            ));
            None
        }
        false => open_ext2(disk, var_slots, "/var won't last"),
    });
    if var.as_ref().is_some_and(|var| !var.was_clean()) {
        let _ = LOG.line(format_args!(
            "files: the disk was in use when Minux stopped. e2fsck can tidy it up"
        ));
    }
    if let Some(var) = &mut var {
        if var.was_repeated() {
            let _ = LOG.line(format_args!(
                "files: finished what was in the disk's journal"
            ));
        }
        if !var.has_journal() {
            let _ = match var.add_journal() {
                Ok(()) => LOG.line(format_args!("files: the disk has a journal now")),
                Err(problem) => LOG.line(format_args!(
                    "files: the disk has no journal, so a crash can harm it: {problem:?}"
                )),
            };
        }
    }
    let usr = usr.and_then(|disk| open_ext2(disk, slots.0, "/usr is empty"));
    Disks {
        var,
        usr: usr.map(|usr| Store::new(usr, slots.1)),
    }
}

/// # Safety
/// Nothing else may use the address, ever.
unsafe fn connect(role: &str, buffer: u64) -> Option<DiskDriver> {
    let driver = look_up(role).ok()?;
    // SAFETY: the caller guarantees it.
    match unsafe { disk::Disk::connect(driver, SPACE, MEMORY, buffer) } {
        Ok(disk) => {
            let disk = disk?;
            let count = disk.blocks().try_into().unwrap_or(u32::MAX);
            let mut whole = DiskDriver {
                disk,
                start: 0,
                count,
            };
            // If there are partitions, only one of them is for this program.
            let mut first = [0; BLOCK];
            whole.read(0, &mut first).ok()?;
            if let Some((start, length)) = find_partition(&first) {
                (whole.start, whole.count) = (start, length.min(count.saturating_sub(start)));
            }
            Some(whole)
        }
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
) -> Option<Ext2<'static, AnyDisk>> {
    let blocks = disk.count;
    let opened = Ext2::open(AnyDisk::Driver(disk), blocks, slots);
    let failed = |problem: &Problem| {
        let _ = LOG.line(format_args!(
            "files: can't use the disk, so {otherwise}: {problem:?}"
        ));
    };
    let mut opened = opened.inspect_err(failed).ok()?;
    opened.set_start_time(date_at_boot().try_into().unwrap_or(u32::MAX));
    Some(opened)
}
