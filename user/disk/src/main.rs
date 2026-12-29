//! The driver for the disk of a virtual machine. It moves blocks between the disk and
//! one page that it shares with the file service.
//!
//! Since the disk writes to memory by itself, this driver could make it write
//! anywhere. It's as trusted as the kernel.

#![no_std]
#![no_main]

use abi::{Error, rights};
use rt::{
    Extra, Message, clock,
    disk::{BLOCK, BROKEN, BUFFER, CRASH, FLUSH, INFO, OK, READ, REFUSED, WRITE},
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
const DATA_PAGE: u64 = 0x10_0010_1000;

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
    /// The shared page.
    data: u64,
    data_frame: u64,
    crashes: bool,
}

fn main(argument: usize) -> u64 {
    let Err(error) = run(argument == 1);
    match error {
        Problem::Unsupported => 1,
        Problem::Kernel(error) => 2 + error as u64,
    }
}

fn run(crashes: bool) -> Result<core::convert::Infallible, Problem> {
    let mut disk = match start::variable(LOCATION).and_then(Location::parse) {
        Some(location) => Some(Disk::set_up(location, crashes)?),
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
        match (request.message.label, &mut disk) {
            (INFO, disk) => {
                answer.label = OK;
                if let Some(disk) = disk {
                    answer.words = [disk.blocks, disk.read_only.into(), 0, 0];
                }
            }
            (BUFFER, Some(disk)) => {
                answer.label = OK;
                extra.send = Some((disk.data_frame, rights::READ | rights::WRITE));
            }
            (label @ (READ | WRITE), Some(disk)) => {
                let (block, write) = (request.message.words[0], label == WRITE);
                if block < disk.blocks && !(write && disk.read_only) {
                    answer.label = disk.transfer(block, write)?;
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
        let (device, queue, data, data_frame, features) = unsafe {
            let device = Device::map(REGISTERS, SPACE, MEMORY, REGISTERS_START, location)?;
            let features = device.negotiate(READ_ONLY | CAN_FLUSH)?;
            let queue = device.queue(0, SPACE, MEMORY, DMA, QUEUE_PAGE)?;
            let (data, frame) = map_for_device(SPACE, MEMORY, DMA, DATA_PAGE)?;
            (device, queue, data, frame, features)
        };
        device.start();
        let sectors = u64::from(device.read_own(0)) | u64::from(device.read_own(4)) << 32;
        Ok(Self {
            queue,
            blocks: sectors / SECTORS,
            read_only: features & READ_ONLY != 0,
            can_flush: features & CAN_FLUSH != 0,
            data,
            data_frame,
            crashes,
        })
    }

    fn transfer(&mut self, block: u64, write: bool) -> Result<u64, Problem> {
        let crash = write && self.crashes && self.starts_with_crash();
        let data = Part {
            address: self.data,
            length: BLOCK as u32,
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
        // SAFETY: the header and the result are in the queue's page, and the data is
        // the page from `map_for_device`.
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
