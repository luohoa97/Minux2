//! The driver for the disk of a virtual machine. It moves blocks between the disk and
//! some pages that it shares with the file service. The disk can have many requests at a time.
//!
//! Since the disk writes to memory by itself, this driver could make it write
//! anywhere. It's as trusted as the kernel.
//!
//! The disk that Minux started from has a partition with the kernels and the boot menu. Only
//! the service that updates the system may change that one. The file service may change the
//! rest, where it checks everything that it reads.

#![no_std]
#![no_main]

use abi::{Error, FRAME_SIZE, rights};
use core::ops::Range;
use rt::{
    Extra, Message, clock,
    disk::{
        self, BLOCK, BROKEN, BUFFER, CRASH, FLUSH, GO_ON, INFO, OK, READ, REFUSED, WAIT, WRITE,
    },
    reply_with,
    service::{self, CALLS, EXTRAS},
    sleep, start, yield_now,
};
use virtio::{Device, LOCATION, Location, Part, Problem, RING_ROOM, Ring, map_for_device, slots};

rt::entry!(main);

/// What init's service list grants.
const REGISTERS: u64 = EXTRAS;
const DMA: u64 = EXTRAS + 1;
const SPACE: u64 = EXTRAS + 2;
const MEMORY: u64 = EXTRAS + 3;

/// Nothing else here uses addresses like these.
const REGISTERS_START: u64 = 0x10_0000_0000;
const QUEUE_PAGE: u64 = 0x10_0010_0000;
/// The page for the service that updates the system.
const UPDATES_PAGE: u64 = 0x10_0020_0000;
/// The first of the other shared pages. All of them have the same page table as the one
/// before, because a new one would take a frame from between theirs.
const DATA_PAGE: u64 = UPDATES_PAGE + FRAME_SIZE;
const PAGES: usize = disk::PAGES;
const _: () = assert!(PAGES < 512);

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

/// Each request has a header, data and a result.
const PARTS: usize = 3;
/// How many the disk can have at the same time.
const SLOTS: usize = slots(PARTS);

/// Where headers and results are in the queue's page. A result takes a whole word.
const HEADER: usize = 16;
const HEADERS: usize = RING_ROOM;
const RESULTS: usize = HEADERS + HEADER * SLOTS;
const WORKED: u32 = 0;
const NO_RESULT: u32 = 0xff;

/// How long the driver keeps looking whether the disk is done before it sleeps in
/// between, in milliseconds. Most requests take far less.
const BUSY_FOR: u64 = 20;
/// When it gives up. Init then resets the disk.
const GIVE_UP_AFTER: u64 = 60_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    /// The disk has it.
    Busy,
    /// It's done, and nobody asked yet how it went.
    Done {
        worked: bool,
    },
}

/// Something for the disk to do.
#[derive(Clone)]
struct Request {
    state: State,
    writes: bool,
    blocks: Range<u64>,
    /// The physical addresses of the data.
    data: Range<u64>,
}

impl Request {
    const NONE: Self = Self {
        state: State::Free,
        writes: false,
        blocks: 0..0,
        data: 0..0,
    };

    /// Whether this must be over before the other one can start. The disk may do what it has
    /// in any order.
    fn is_in_the_way_of(&self, other: &Self) -> bool {
        let meet = |a: &Range<u64>, b: &Range<u64>| a.start < b.end && b.start < a.end;
        self.state == State::Busy
            && (meet(&self.data, &other.data)
                || (self.writes || other.writes) && meet(&self.blocks, &other.blocks))
    }
}

struct Disk {
    ring: Ring<PARTS>,
    requests: [Request; SLOTS],
    /// A write failed that nobody asked about.
    lost: bool,
    blocks: u64,
    read_only: bool,
    can_flush: bool,
    /// The shared pages: where the first is, and the frames of all. They're in a row, also for
    /// the disk.
    data: u64,
    frames: [u64; PAGES],
    pages: usize,
    /// The same for the one page of the service that updates the system.
    updates: (u64, u64),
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
            allowed = allowed.filter(|disk| disk.system.is_some());
        }
        let words = request.message.words;
        match (request.message.label, allowed) {
            (INFO, disk) => {
                answer.label = OK;
                if let Some(disk) = disk {
                    let pages = disk.frames(updates).len() as u64;
                    answer.words = [disk.blocks, disk.read_only.into(), pages, 0];
                }
            }
            (BUFFER, Some(disk)) => {
                let page = usize::try_from(words[0]).unwrap_or(usize::MAX);
                if let Some(frame) = disk.frames(updates).get(page) {
                    answer.label = OK;
                    extra.send = Some((*frame, rights::READ | rights::WRITE));
                }
            }
            (label @ (READ | WRITE), Some(disk)) => {
                let [block, count, page, how] = words;
                let writes = label == WRITE;
                if let Some(data) = disk.place(page, count, updates)
                    && disk.has(block, count)
                    && (!writes || disk.may_write(block, count, updates))
                {
                    let crash = writes && disk.crashes && disk.has_crash(page, count);
                    let slot = disk.start(block..block + count, data, writes)?;
                    if crash {
                        rt::exit(666);
                    }
                    answer.label = match how {
                        GO_ON => OK,
                        _ => disk.finish(slot)?,
                    };
                }
            }
            (WAIT, Some(disk)) => {
                if let Some(data) = disk.place(words[0], 1, updates) {
                    let known = disk.requests.iter().position(|request| {
                        request.state != State::Free && request.data.start == data.start
                    });
                    if let Some(slot) = known {
                        answer.label = disk.finish(slot)?;
                    }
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
        let (device, ring, updates, features) = unsafe {
            let device = Device::map(REGISTERS, SPACE, MEMORY, REGISTERS_START, location)?;
            let features = device.negotiate(READ_ONLY | CAN_FLUSH)?;
            let ring = device.ring(0, false, SPACE, MEMORY, DMA, QUEUE_PAGE)?;
            let updates = map_for_device(SPACE, MEMORY, DMA, UPDATES_PAGE)?;
            (device, ring, updates, features)
        };
        // SAFETY: as above.
        let (data, frame) = unsafe { map_for_device(SPACE, MEMORY, DMA, DATA_PAGE) }?;
        let mut frames = [frame; PAGES];
        let mut pages = 1;
        while pages < PAGES {
            let address = DATA_PAGE + pages as u64 * FRAME_SIZE;
            // SAFETY: as above.
            let Ok(next) = (unsafe { map_for_device(SPACE, MEMORY, DMA, address) }) else {
                // It also works with less memory.
                break;
            };
            if next.0 != data + pages as u64 * FRAME_SIZE {
                break;
            }
            frames[pages] = next.1;
            pages += 1;
        }
        device.start();
        let sectors = u64::from(device.read_own(0)) | u64::from(device.read_own(4)) << 32;
        let mut disk = Self {
            ring,
            requests: [Request::NONE; SLOTS],
            lost: false,
            blocks: sectors / SECTORS,
            read_only: features & READ_ONLY != 0,
            can_flush: features & CAN_FLUSH != 0,
            data,
            frames,
            pages,
            updates,
            system: None,
            crashes,
        };
        if disk.blocks > 0 {
            let slot = disk.start(0..1, data..data + FRAME_SIZE, false)?;
            if disk.finish(slot)? == OK {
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
        }
        Ok(disk)
    }

    /// The pages that someone shares with this driver.
    fn frames(&self, updates: bool) -> &[u64] {
        match updates {
            true => core::slice::from_ref(&self.updates.1),
            false => &self.frames[..self.pages],
        }
    }

    /// Where some of those pages are for the disk, if they exist.
    fn place(&self, page: u64, count: u64, updates: bool) -> Option<Range<u64>> {
        let pages = self.frames(updates).len() as u64;
        let start = if updates { self.updates.0 } else { self.data } + page.min(pages) * FRAME_SIZE;
        let fits = count > 0 && page < pages && count <= pages - page;
        fits.then(|| start..start + count * FRAME_SIZE)
    }

    fn has(&self, block: u64, count: u64) -> bool {
        block < self.blocks && count <= self.blocks - block
    }

    /// Anyone who may use a normal disk may write to all of it. The blocks must exist.
    fn may_write(&self, block: u64, count: u64, updates: bool) -> bool {
        let within = |part: &Range<u64>| part.start <= block && block + count <= part.end;
        !self.read_only
            && match &self.system {
                None => !updates,
                Some([boot, files]) => within(files) || updates && within(boot),
            }
    }

    fn has_crash(&self, page: u64, count: u64) -> bool {
        (page..page + count).any(|page| {
            let page = DATA_PAGE + page * FRAME_SIZE;
            // SAFETY: the page is mapped, and bytes can have any value.
            let start = unsafe { (page as *const [u8; CRASH.len()]).read_volatile() };
            start == *CRASH
        })
    }

    /// Gives the disk something to do, and returns its slot. All blocks must exist, and the
    /// data must be from [`Self::place`]. This first waits for what is in the way.
    fn start(
        &mut self,
        blocks: Range<u64>,
        data: Range<u64>,
        writes: bool,
    ) -> Result<usize, Problem> {
        let request = Request {
            state: State::Busy,
            writes,
            blocks,
            data,
        };
        self.wait(|disk| {
            let mut others = disk.requests.iter();
            !others.any(|other| other.is_in_the_way_of(&request))
        })?;
        for slot in 0..SLOTS {
            // Those pages have something else now, so nobody can ask about the old request.
            if self.requests[slot].data.start == request.data.start {
                self.forget(slot);
            }
        }
        let slot = self.free_slot()?;
        let part = Part {
            address: request.data.start,
            length: (request.data.end - request.data.start) as u32,
            device_writes: !writes,
        };
        let kind = if writes { DISK_WRITE } else { DISK_READ };
        let header = self.prepare(slot, kind, request.blocks.start * SECTORS);
        self.requests[slot] = request;
        self.send(slot, [header, part]);
        Ok(slot)
    }

    /// Forgets how a request went, unless the disk still has it.
    fn forget(&mut self, slot: usize) {
        let request = &mut self.requests[slot];
        if let State::Done { worked } = request.state {
            self.lost |= request.writes && !worked;
            request.state = State::Free;
        }
    }

    fn free_slot(&mut self) -> Result<usize, Problem> {
        let find = |disk: &Self, free: fn(State) -> bool| {
            let mut requests = disk.requests.iter();
            requests.position(|request| free(request.state))
        };
        if let Some(slot) = find(self, |state| state == State::Free) {
            return Ok(slot);
        }
        let is_done = |state| state != State::Busy;
        self.wait(|disk| find(disk, is_done).is_some())?;
        let slot = find(self, is_done).expect("just waited for one");
        self.forget(slot);
        Ok(slot)
    }

    /// Returns once everything written so far stays.
    fn flush(&mut self) -> Result<u64, Problem> {
        // The disk only has to keep what it finished before this.
        self.wait(|disk| disk.ring.busy() == 0)?;
        for slot in 0..SLOTS {
            self.forget(slot);
        }
        if core::mem::take(&mut self.lost) {
            return Ok(BROKEN);
        }
        if !self.can_flush {
            // Then it writes everything through right away.
            return Ok(OK);
        }
        let slot = self.free_slot()?;
        self.requests[slot] = Request {
            state: State::Busy,
            ..Request::NONE
        };
        // There is no data, so this splits the header.
        let header = self.prepare(slot, DISK_FLUSH, 0);
        let half = |i| Part {
            address: header.address + i * HEADER as u64 / 2,
            length: HEADER as u32 / 2,
            device_writes: false,
        };
        self.send(slot, [half(0), half(1)]);
        self.finish(slot)
    }

    /// Writes the header of a request.
    fn prepare(&mut self, slot: usize, kind: u32, sector: u64) -> Part {
        let at = HEADERS + HEADER * slot;
        let words = [kind, 0, sector as u32, (sector >> 32) as u32];
        for (i, word) in words.into_iter().enumerate() {
            self.ring.put_word(at + 4 * i, word);
        }
        self.ring.put_word(RESULTS + 4 * slot, NO_RESULT);
        Part {
            address: self.ring.physical(at),
            length: HEADER as u32,
            device_writes: false,
        }
    }

    fn send(&mut self, slot: usize, [first, second]: [Part; 2]) {
        let result = Part {
            address: self.ring.physical(RESULTS + 4 * slot),
            length: 1,
            device_writes: true,
        };
        // SAFETY: the header and the result are in the queue's page, and the data is in
        // the pages from `map_for_device`.
        unsafe { self.ring.send(slot, [first, second, result]) };
        self.ring.notify();
    }

    /// Waits for a request, and frees its slot. Returns the label for the reply.
    fn finish(&mut self, slot: usize) -> Result<u64, Problem> {
        self.wait(|disk| disk.requests[slot].state != State::Busy)?;
        let request = &mut self.requests[slot];
        let state = core::mem::replace(&mut request.state, State::Free);
        Ok(match state {
            State::Done { worked: true } => OK,
            _ => BROKEN,
        })
    }

    /// Waits until the disk is done with what someone needs.
    fn wait(&mut self, is_enough: impl Fn(&Self) -> bool) -> Result<(), Problem> {
        let start = clock();
        loop {
            while let Some((slot, _)) = self.ring.take_done() {
                let worked = self.ring.word(RESULTS + 4 * slot) == WORKED;
                self.requests[slot].state = State::Done { worked };
            }
            if is_enough(self) {
                return Ok(());
            }
            match clock() - start {
                ..BUSY_FOR => yield_now(),
                BUSY_FOR..GIVE_UP_AFTER => sleep(1),
                _ => return Err(Problem::Kernel(Error::TimedOut)),
            }
        }
    }
}
