//! The driver for the disk of a virtual machine. It moves blocks between the disk and
//! a few pages that it shares with the file service.
//!
//! Since the disk writes to memory by itself, this driver could make it write
//! anywhere. It's as trusted as the kernel.
//!
//! The disk that Minux started from has a partition with the kernels and the boot menu. Only
//! the service that updates the system may change that one. The file service may change the
//! rest, where it checks everything that it reads.

#![no_std]
#![no_main]

use abi::{Error, rights};
use core::ops::Range;
use rt::{
    Extra, Message, clock,
    disk::{self, BLOCK, BROKEN, BUFFER, CRASH, FLUSH, INFO, OK, READ, REFUSED, WRITE},
    reply_with,
    service::{self, CALLS, EXTRAS},
    sleep, start, yield_now,
};
use virtio::{Device, LOCATION, Location, Part, Problem, QUEUE_ROOM, Queue, map_for_device};

rt::entry!(main);

/// What init's service list grants.
const REGISTERS: u64 = EXTRAS;
const DMA: u64 = EXTRAS + 1;
const SPACE: u64 = EXTRAS + 2;
const MEMORY: u64 = EXTRAS + 3;

/// Nothing else here uses addresses like these.
const REGISTERS_START: u64 = 0x10_0000_0000;
const QUEUE_PAGE: u64 = 0x10_0010_0000;
/// The first of the shared pages.
const DATA_PAGE: u64 = 0x10_0010_1000;

/// How many pages there are to move blocks. The last one is only for the service that updates
/// the system.
const PAGES: usize = disk::PAGES + 1;
const LAST: usize = PAGES - 1;

/// The disk can only be read.
const READ_ONLY: u64 = 1 << 5;
/// It can be told to make things stay.
const CAN_FLUSH: u64 = 1 << 9;

/// Sizes are in units of this, whatever the disk really has.
const SECTOR: u64 = 512;
const SECTORS: u64 = BLOCK as u64 / SECTOR;

/// Numbers of requests.
const DISK_READ: u32 = 0;
const DISK_WRITE: u32 = 1;
const DISK_FLUSH: u32 = 4;

/// Where a request is in the queue's page: its header, and how it went.
const HEADER: usize = QUEUE_ROOM;
const RESULT: usize = HEADER + 16;
const WORKED: u8 = 0;
const NO_RESULT: u8 = 0xff;

/// How long the driver keeps looking whether the disk is done before it sleeps in
/// between, in milliseconds. Most requests take far less.
const BUSY_FOR: u64 = 20;
/// When it gives up. Init then resets the disk.
const GIVE_UP_AFTER: u64 = 60_000;

struct Disk {
    queue: Queue,
    blocks: u64,
    read_only: bool,
    can_flush: bool,
    /// The shared pages: where the first is, and the frames of all. They're in a row, also for
    /// the disk.
    data: u64,
    frames: [u64; PAGES],
    pages: usize,
    /// If Minux started from this disk, the blocks of the boot partition and of the store.
    system: Option<[Range<u64>; 2]>,
    crashes: bool,
}

/// The argument is the badge of the service that updates the system, or 0 if there is none.
/// With 1, which is never such a badge, it's for a test.
fn main(argument: usize) -> u64 {
    let Err(error) = run(argument as u64);
    match error {
        Problem::Unsupported => 1,
        Problem::Kernel(error) => 2 + error as u64,
    }
}

fn run(argument: u64) -> Result<core::convert::Infallible, Problem> {
    let mut disk = match start::variable(LOCATION).and_then(Location::parse) {
        Some(location) => Some(Disk::set_up(location, argument == 1)?),
        None => None,
    };
    service::ready()?;
    loop {
        let request = CALLS.recv()?;
        let mut answer = Message {
            label: REFUSED,
            ..Message::default()
        };
        let mut extra = Extra::default();
        // It has nothing to do with other disks, and has a page for itself.
        let updates = argument > 1 && request.badge == argument;
        let mut allowed = disk.as_mut();
        if updates {
            allowed = allowed.filter(|disk| disk.system.is_some() && disk.pages == PAGES);
        }
        match (request.message.label, allowed) {
            (INFO, disk) => {
                answer.label = OK;
                if let Some(disk) = disk {
                    let pages = if updates { 1 } else { disk.room() as u64 };
                    answer.words = [disk.blocks, disk.read_only.into(), pages, 0];
                }
            }
            (BUFFER, Some(disk)) => {
                let page = usize::try_from(request.message.words[0]).unwrap_or(PAGES);
                let frames = match updates {
                    true => &disk.frames[LAST..],
                    false => &disk.frames[..disk.room()],
                };
                if let Some(frame) = frames.get(page) {
                    answer.label = OK;
                    extra.send = Some((*frame, rights::READ | rights::WRITE));
                }
            }
            (READ, Some(disk)) => {
                let [block, count, page, _] = request.message.words;
                let fits = |from: u64, room: u64| from < room && count <= room - from;
                let (page, fits_there) = match updates {
                    true => (LAST as u64, page == 0 && count == 1),
                    false => (page, fits(page, disk.room() as u64)),
                };
                if count > 0 && fits(block, disk.blocks) && fits_there {
                    answer.label = disk.transfer(block, count, page, false)?;
                }
            }
            (WRITE, Some(disk)) => {
                let block = request.message.words[0];
                if block < disk.blocks && !disk.read_only && disk.may_write(block, updates) {
                    let page = if updates { LAST as u64 } else { 0 };
                    answer.label = disk.transfer(block, 1, page, true)?;
                }
            }
            (FLUSH, Some(disk)) => answer.label = disk.flush()?,
            _ => {}
        }
        // The caller may be gone.
        let _ = reply_with(answer, extra);
    }
}

impl Disk {
    fn set_up(location: Location, crashes: bool) -> Result<Self, Problem> {
        // SAFETY: nothing else uses these addresses. Init resets the device before this
        // program starts, and before it frees the memory.
        let (device, queue, data, frame, features) = unsafe {
            let device = Device::map(REGISTERS, SPACE, MEMORY, REGISTERS_START, location)?;
            let features = device.negotiate(READ_ONLY | CAN_FLUSH)?;
            let queue = device.queue(0, SPACE, MEMORY, DMA, QUEUE_PAGE)?;
            let (data, frame) = map_for_device(SPACE, MEMORY, DMA, DATA_PAGE)?;
            (device, queue, data, frame, features)
        };
        let mut frames = [frame; PAGES];
        let mut pages = 1;
        while pages < PAGES {
            let address = DATA_PAGE + pages as u64 * BLOCK as u64;
            // SAFETY: as above.
            let Ok(next) = (unsafe { map_for_device(SPACE, MEMORY, DMA, address) }) else {
                // It also works with less memory.
                break;
            };
            if next.0 != data + pages as u64 * BLOCK as u64 {
                break;
            }
            frames[pages] = next.1;
            pages += 1;
        }
        device.start();
        let sectors = u64::from(device.read_own(0)) | u64::from(device.read_own(4)) << 32;
        let mut disk = Self {
            queue,
            blocks: sectors / SECTORS,
            read_only: features & READ_ONLY != 0,
            can_flush: features & CAN_FLUSH != 0,
            data,
            frames,
            pages,
            system: None,
            crashes,
        };
        if disk.blocks > 0 && disk.transfer(0, 1, 0, false)? == OK {
            // SAFETY: the page is mapped, and the disk is done with it.
            let first = unsafe { (DATA_PAGE as *const [u8; BLOCK]).read_volatile() };
            let parts = [
                store::find_boot_partition(&first),
                store::find_partition(&first),
            ];
            let range = |(start, count)| u64::from(start)..u64::from(start) + u64::from(count);
            if let [Some(boot), Some(files)] = parts {
                disk.system = Some([range(boot), range(files)]);
            }
        }
        Ok(disk)
    }

    /// How many pages there are for everyone but the service that updates the system.
    fn room(&self) -> usize {
        self.pages.min(LAST)
    }

    /// Anyone who may use a normal disk may write to all of it.
    fn may_write(&self, block: u64, updates: bool) -> bool {
        match &self.system {
            None => !updates,
            Some([boot, files]) => files.contains(&block) || updates && boot.contains(&block),
        }
    }

    /// Moves `count` blocks from or to the shared pages from `page` on. All must exist.
    fn transfer(&mut self, block: u64, count: u64, page: u64, write: bool) -> Result<u64, Problem> {
        let crash = write && self.crashes && self.starts_with_crash();
        let data = Part {
            address: self.data + page * BLOCK as u64,
            length: count as u32 * BLOCK as u32,
            device_writes: !write,
        };
        let kind = if write { DISK_WRITE } else { DISK_READ };
        self.send(kind, block * SECTORS, Some(data));
        if crash {
            rt::exit(666);
        }
        self.finish()
    }

    fn starts_with_crash(&self) -> bool {
        // SAFETY: the page is mapped, and bytes can have any value.
        let start = unsafe { (DATA_PAGE as *const [u8; CRASH.len()]).read_volatile() };
        start == *CRASH
    }

    fn flush(&mut self) -> Result<u64, Problem> {
        if !self.can_flush {
            // Then it writes everything through right away.
            return Ok(OK);
        }
        self.send(DISK_FLUSH, 0, None);
        self.finish()
    }

    fn send(&mut self, kind: u32, sector: u64, data: Option<Part>) {
        let header = u128::from(sector) << 64 | u128::from(kind);
        for (i, byte) in header.to_le_bytes().into_iter().enumerate() {
            self.queue.put_byte(HEADER + i, byte);
        }
        self.queue.put_byte(RESULT, NO_RESULT);
        let header = Part {
            address: self.queue.physical(HEADER),
            length: 16,
            device_writes: false,
        };
        let result = Part {
            address: self.queue.physical(RESULT),
            length: 1,
            device_writes: true,
        };
        // SAFETY: the header and the result are in the queue's page, and the data is in
        // the pages from `map_for_device`.
        unsafe {
            match data {
                Some(data) => self.queue.send(&[header, data, result]),
                None => self.queue.send(&[header, result]),
            }
        }
    }

    /// Waits for the last request. Returns the label for the reply.
    fn finish(&mut self) -> Result<u64, Problem> {
        let start = clock();
        while !self.queue.is_done() {
            match clock() - start {
                ..BUSY_FOR => yield_now(),
                BUSY_FOR..GIVE_UP_AFTER => sleep(1),
                _ => return Err(Problem::Kernel(Error::TimedOut)),
            }
        }
        Ok(match self.queue.get_byte(RESULT) {
            WORKED => OK,
            _ => BROKEN,
        })
    }
}
