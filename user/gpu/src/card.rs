//! A graphics card of a virtual machine, which is called virtio-gpu. It keeps its own copy of
//! a picture, and only looks at ours when it's told to.
//!
//! This only uses its commands for flat pictures. Those for 3D go through the same queue and
//! start with the same header, so they would be more numbers here: the
//! context that a command belongs to is in the header, and [`FEATURES`] has to ask for them.

use abi::FRAME_SIZE;
use rt::{clock, gpu::Area, sleep, yield_now};
use virtio::{Device, Location, Part, Problem, Ring, map_for_device, slots};

use crate::{DMA, MEMORY, REGISTERS, SPACE};

/// Nothing else here uses addresses like these.
const REGISTERS_START: u64 = 0x10_0000_0000;
const RING_PAGE: u64 = 0x10_0010_0000;
const COMMANDS_PAGE: u64 = 0x10_0010_1000;
const LIST_PAGE: u64 = 0x10_0010_2000;

/// The queue for commands. The other one is only for a cursor.
const CONTROL: u16 = 0;

/// None. The first bit would be for 3D commands.
const FEATURES: u64 = 0;

/// The card's own registers: what happened, and what of that the driver knows.
const EVENTS: u64 = 0;
const EVENTS_KNOWN: u64 = 4;
/// Someone changed the size of the window.
const SIZE_CHANGED: u32 = 1;

/// Commands and answers.
const DISPLAY_INFO: u32 = 0x100;
const CREATE: u32 = 0x101;
const DESTROY: u32 = 0x102;
const SHOW: u32 = 0x103;
const FLUSH: u32 = 0x104;
const TRANSFER: u32 = 0x105;
const ATTACH: u32 = 0x106;
const DETACH: u32 = 0x107;
const DONE: u32 = 0x1100;
const DONE_WITH_INFO: u32 = 0x1101;

/// Blue in the lowest byte, then green, red, and one that doesn't matter.
const BGRX: u32 = 2;

/// Each slot of the ring has this much room for its command, and then for the answer.
const COMMAND_ROOM: usize = 64;
const ANSWER_ROOM: usize = 32;
const SLOT: usize = COMMAND_ROOM + ANSWER_ROOM;
const HEADER: usize = 24;
/// The one answer that is longer has a place of its own.
const INFO: usize = slots(2) * SLOT;
const INFO_SIZE: usize = HEADER + 16 * 24;
const _: () = assert!(INFO + INFO_SIZE <= FRAME_SIZE as usize);

/// Pieces of memory that are one after another for the card.
const MOST_PIECES: usize = (FRAME_SIZE as usize - HEADER - 8) / 16;

/// How long the driver only looks whether the card is done, and how long it waits at all, in
/// milliseconds. Copying a whole picture takes one or two.
const BUSY_FOR: u64 = 20;
const PATIENCE: u64 = 500;

/// The card isn't done in time.
#[derive(Clone, Copy, Debug)]
pub struct Late;

/// A command, as 32-bit words.
#[derive(Clone, Copy)]
struct Command {
    words: [u32; COMMAND_ROOM / 4],
    length: usize,
}

impl Command {
    fn new(kind: u32, words: &[u32]) -> Self {
        let mut command = Self {
            words: [0; COMMAND_ROOM / 4],
            length: HEADER / 4 + words.len(),
        };
        // The rest of the header is about fences and contexts.
        command.words[0] = kind;
        command.words[HEADER / 4..command.length].copy_from_slice(words);
        command
    }
}

/// A page that the card uses too, so there are no references to it.
struct Page {
    address: u64,
    physical: u64,
}

impl Page {
    fn new(address: u64) -> Result<Self, Problem> {
        // SAFETY: nothing else uses these addresses, and init resets the card before it
        // frees the memory.
        let (physical, _) = unsafe { map_for_device(SPACE, MEMORY, DMA, address) }?;
        Ok(Self { address, physical })
    }

    fn put(&self, at: usize, value: u32) {
        assert!(at.is_multiple_of(4) && at < FRAME_SIZE as usize);
        // SAFETY: it's in the page.
        unsafe { ((self.address + at as u64) as *mut u32).write_volatile(value) }
    }

    fn get(&self, at: usize) -> u32 {
        assert!(at.is_multiple_of(4) && at < FRAME_SIZE as usize);
        // SAFETY: as above.
        unsafe { ((self.address + at as u64) as *const u32).read_volatile() }
    }
}

/// Where a picture is in memory, for the card.
pub struct Pieces {
    /// Physical addresses and lengths.
    list: [(u64, u32); MOST_PIECES],
    count: usize,
}

impl Pieces {
    pub const EMPTY: Self = Self {
        list: [(0, 0); MOST_PIECES],
        count: 0,
    };

    pub fn clear(&mut self) {
        self.count = 0;
    }

    /// Adds a frame at the end. Returns whether there was room.
    pub fn add(&mut self, frame: u64) -> bool {
        if let Some((start, length)) = self.list[..self.count].last_mut()
            && *start + u64::from(*length) == frame
        {
            *length += FRAME_SIZE as u32;
            return true;
        }
        let Some(place) = self.list.get_mut(self.count) else {
            return false;
        };
        *place = (frame, FRAME_SIZE as u32);
        self.count += 1;
        true
    }
}

pub struct Card {
    device: Device,
    ring: Ring<2>,
    commands: Page,
    list: Page,
}

impl Card {
    pub fn set_up(location: Location) -> Result<Self, Problem> {
        // SAFETY: nothing else uses these addresses. Init resets the card before this program
        // starts, and before it frees the memory.
        let (device, ring) = unsafe {
            let device = Device::map(REGISTERS, SPACE, MEMORY, REGISTERS_START, location)?;
            device.negotiate(FEATURES)?;
            let ring = device.ring(CONTROL, false, SPACE, MEMORY, DMA, RING_PAGE)?;
            (device, ring)
        };
        let card = Self {
            commands: Page::new(COMMANDS_PAGE)?,
            list: Page::new(LIST_PAGE)?,
            device,
            ring,
        };
        card.device.start();
        Ok(card)
    }

    /// Whether the window has another size since the last time.
    pub fn size_changed(&self) -> bool {
        if self.device.read_own(EVENTS) & SIZE_CHANGED == 0 {
            return false;
        }
        // First, so that this can't miss another change.
        self.device.write_own(EVENTS_KNOWN, SIZE_CHANGED);
        true
    }

    /// Waits until the card has done everything. Returns whether it understood all of it.
    fn finish(&mut self) -> Result<bool, Late> {
        let start = clock();
        let mut good = true;
        while self.ring.busy() != 0 {
            if let Some((slot, _)) = self.ring.take_done() {
                let answer = self.commands.get(slot * SLOT + COMMAND_ROOM);
                good &= matches!(answer, DONE | DONE_WITH_INFO);
                continue;
            }
            match clock() - start {
                ..BUSY_FOR => yield_now(),
                BUSY_FOR..PATIENCE => sleep(1),
                _ => return Err(Late),
            }
        }
        Ok(good)
    }

    /// Lets the card do some commands, one after another. Those from before must be done,
    /// so this waits for them first. With [`Late`], the card may still do them.
    fn run(&mut self, commands: impl Iterator<Item = Command>) -> Result<bool, Late> {
        self.finish()?;
        for (slot, command) in commands.enumerate() {
            let at = slot * SLOT;
            for (i, word) in command.words[..command.length].iter().enumerate() {
                self.commands.put(at + 4 * i, *word);
            }
            self.commands.put(at + COMMAND_ROOM, 0);
            let physical = self.commands.physical;
            let first = Part {
                address: physical + at as u64,
                length: 4 * command.length as u32,
                device_writes: false,
            };
            let answer = Part {
                address: physical + (at + COMMAND_ROOM) as u64,
                length: ANSWER_ROOM as u32,
                device_writes: true,
            };
            // SAFETY: both are in the page for commands.
            unsafe { self.ring.send(slot, [first, answer]) };
        }
        self.ring.notify();
        self.finish()
    }

    /// The same for a single command that is already in one of the pages.
    fn run_one(&mut self, command: Part, answer: Part) -> Result<bool, Late> {
        // SAFETY: the callers only name places in the pages for the card, and `finish` said
        // that nothing else uses the slot.
        unsafe { self.ring.send(0, [command, answer]) };
        self.ring.notify();
        self.finish()
    }

    /// Asks how large the window is.
    pub fn size(&mut self) -> Result<Option<(u32, u32)>, Late> {
        self.finish()?;
        for i in 0..HEADER / 4 {
            let word = if i == 0 { DISPLAY_INFO } else { 0 };
            self.commands.put(4 * i, word);
        }
        self.commands.put(INFO, 0);
        // Where `finish` looks, because this answer goes elsewhere.
        self.commands.put(COMMAND_ROOM, DONE);
        let part = |at: usize, length: usize, device_writes| Part {
            address: self.commands.physical + at as u64,
            length: length as u32,
            device_writes,
        };
        let (command, answer) = (part(0, HEADER, false), part(INFO, INFO_SIZE, true));
        self.run_one(command, answer)?;
        // The first screen: its place, its size, and whether it's on.
        let [width, height, on] = [8, 12, 16].map(|at| self.commands.get(INFO + HEADER + at));
        let is_there = self.commands.get(INFO) == DONE_WITH_INFO && on != 0;
        Ok((is_there && width != 0 && height != 0).then_some((width, height)))
    }

    /// Makes the card's copy of a picture, which is at `pieces` in our memory. Does so again
    /// if the last try was late.
    pub fn create(
        &mut self,
        number: u32,
        (width, height): (u32, u32),
        pieces: &Pieces,
    ) -> Result<bool, Late> {
        // Mostly there is none, and then the card refuses.
        self.destroy(number)?;
        let create = Command::new(CREATE, &[number, BGRX, width, height]);
        if !self.run([create].into_iter())? {
            return Ok(false);
        }
        let list = &pieces.list[..pieces.count];
        let head = Command::new(ATTACH, &[number, list.len() as u32]);
        let pieces = list
            .iter()
            .flat_map(|(start, length)| [*start as u32, (*start >> 32) as u32, *length, 0]);
        let words = head.words[..head.length].iter().copied().chain(pieces);
        let mut length = 0;
        for word in words {
            self.list.put(length, word);
            length += 4;
        }
        self.commands.put(COMMAND_ROOM, 0);
        let command = Part {
            address: self.list.physical,
            length: length as u32,
            device_writes: false,
        };
        let answer = Part {
            address: self.commands.physical + COMMAND_ROOM as u64,
            length: ANSWER_ROOM as u32,
            device_writes: true,
        };
        self.run_one(command, answer)
    }

    /// Lets the card forget where the picture is in our memory. It keeps its copy.
    pub fn detach(&mut self, number: u32) -> Result<(), Late> {
        self.run([Command::new(DETACH, &[number, 0])].into_iter())?;
        Ok(())
    }

    /// Lets the card forget its copy.
    pub fn destroy(&mut self, number: u32) -> Result<(), Late> {
        self.run([Command::new(DESTROY, &[number, 0])].into_iter())?;
        Ok(())
    }

    /// Copies parts of a picture to the card, and then shows all of them at once. Switches
    /// to that picture before if `switch` says so.
    pub fn draw(
        &mut self,
        number: u32,
        (width, height): (u32, u32),
        areas: [Area; 4],
        switch: bool,
    ) -> Result<bool, Late> {
        let place = |area: Area| {
            let Area {
                left,
                top,
                right,
                bottom,
            } = area;
            [left, top, right - left, bottom - top].map(u32::from)
        };
        let all = areas.into_iter().fold(Area::default(), Area::with);
        let parts = areas.into_iter().filter(|area| !area.is_empty());
        let transfers = parts.map(|area| {
            let [x, y, w, h] = place(area);
            // At most `MOST_FRAMES` pages, so it fits.
            let offset = 4 * (y * width + x);
            Command::new(TRANSFER, &[x, y, w, h, offset, 0, number, 0])
        });
        let show = Command::new(SHOW, &[0, 0, width, height, 0, number]);
        let [x, y, w, h] = place(all);
        let flush = Command::new(FLUSH, &[x, y, w, h, number, 0]);
        self.run(transfers.chain(switch.then_some(show)).chain([flush]))
    }
}
