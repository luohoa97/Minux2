//! A graphics card of a virtual machine, which is called virtio-gpu. It keeps its own copy of
//! a picture, and only looks at ours when it's told to.
//!
//! Some cards also take commands for 3D, which are called virgl. They go through the same
//! queue. The driver waits for its own commands for pictures, but never for those that it
//! passes on for programs. So they have slots of their own in the queue.

use abi::FRAME_SIZE;
use rt::{
    clock,
    gpu::Area,
    gpu3d::{self, Kind, Shape},
    sleep, yield_now,
};
use virtio::{Device, Location, Part, Problem, Ring, TABLES, map_for_device, slots};

use crate::{DMA, MEMORY, REGISTERS, SPACE};

/// Nothing else here uses addresses like these.
const REGISTERS_START: u64 = 0x10_0000_0000;
const RING_PAGE: u64 = 0x10_0010_0000;
const COMMANDS_PAGE: u64 = 0x10_0010_1000;
const LIST_PAGE: u64 = 0x10_0010_2000;
const INFO_PAGE: u64 = 0x10_0010_3000;
/// One for each slot for programs.
const TABLE_PAGES: u64 = 0x10_0011_0000;

/// The queue for commands. The other one is only for a cursor.
const CONTROL: u16 = 0;

/// 3D commands. They are only of use together with [`TABLES`].
const VIRGL: u64 = 1;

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
const SET_INFO: u32 = 0x108;
const GET_SET: u32 = 0x109;
const DONE_WITH_SET: u32 = 0x1103;
const CONTEXT_CREATE: u32 = 0x200;
const CONTEXT_DESTROY: u32 = 0x201;
const CONTEXT_ATTACH: u32 = 0x202;
const CONTEXT_DETACH: u32 = 0x203;
const CREATE_3D: u32 = 0x204;
const TO_CARD_3D: u32 = 0x205;
const FROM_CARD_3D: u32 = 0x206;
const SUBMIT: u32 = 0x207;
const DONE: u32 = 0x1100;
const DONE_WITH_INFO: u32 = 0x1101;
const DONE_WITH_SET_INFO: u32 = 0x1102;
/// All good answers are below this.
const PROBLEMS: u32 = 0x1200;

/// Flag of a command: the answer only comes once the real card has done all of it, and not
/// when it has only been told.
const FENCE: u32 = 1;

/// The sets of what a card can do, which are the versions of virgl.
const VIRGL_SETS: [u32; 2] = [1, 2];
/// The card has so many sets at most. The others are for other kinds of commands.
const MOST_SETS: u32 = 8;

/// Blue in the lowest byte, then green, red, and one that doesn't matter.
const BGRX: u32 = 2;

/// Each slot of the ring has this much room for its command, and then for the answer.
const COMMAND_ROOM: usize = 96;
const ANSWER_ROOM: usize = 32;
const SLOT: usize = COMMAND_ROOM + ANSWER_ROOM;
const HEADER: usize = 24;
const _: () = assert!(slots(2) * SLOT <= FRAME_SIZE as usize);
/// Longer answers have a page of their own.
const INFO_SIZE: usize = HEADER + 16 * 24;

/// The first slots are for what the driver waits for. The others are for programs.
const OWN_SLOTS: usize = 8;
pub const SHARED_SLOTS: usize = slots(2) - OWN_SLOTS;

/// Pieces of memory that are one after another for the card.
const MOST_PIECES: usize = gpu3d::MOST_PIECES;
/// They fit into a page with the start of the command that names them, and also as a table
/// with the command and the answer.
const _: () = assert!(HEADER + 8 + 16 * MOST_PIECES <= FRAME_SIZE as usize);
const _: () = assert!(16 * (MOST_PIECES + 2) <= FRAME_SIZE as usize);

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

    /// A command that belongs to a context, which has the resources of one program.
    fn in_context(mut self, context: u32) -> Self {
        self.words[4] = context;
        self
    }

    fn with_fence(mut self, fence: u32) -> Self {
        self.words[1] = FENCE;
        self.words[2] = fence;
        self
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

    pub fn is_empty(&self) -> bool {
        self.count == 0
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

/// What the 3D commands need.
struct Shared {
    kind: Kind,
    tables: [Page; SHARED_SLOTS],
    /// Bits of slots that the card is done with and nobody asked about, and which of them it
    /// refused.
    done: u32,
    refused: u32,
    /// Whether it can fill textures with zeros.
    can_clear: bool,
    /// The last number of a fence. The card compares them, and they never get to 0 again.
    fence: u32,
}

pub struct Card {
    device: Device,
    ring: Ring<2>,
    commands: Page,
    list: Page,
    info: Page,
    shared: Option<Shared>,
}

/// A slot for the command of a program. See [`Card::take_done`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot(pub usize);

impl Card {
    pub fn set_up(location: Location) -> Result<Self, Problem> {
        // SAFETY: nothing else uses these addresses. Init resets the card before this program
        // starts, and before it frees the memory.
        let (device, ring, features) = unsafe {
            let device = Device::map(REGISTERS, SPACE, MEMORY, REGISTERS_START, location)?;
            let features = device.negotiate(VIRGL | TABLES)?;
            let ring = device.ring(CONTROL, false, SPACE, MEMORY, DMA, RING_PAGE)?;
            (device, ring, features)
        };
        let mut card = Self {
            commands: Page::new(COMMANDS_PAGE)?,
            list: Page::new(LIST_PAGE)?,
            info: Page::new(INFO_PAGE)?,
            device,
            ring,
            shared: None,
        };
        card.device.start();
        if features & (VIRGL | TABLES) == VIRGL | TABLES
            && let Some(kind) = card.find_set().map_err(|Late| Problem::Unsupported)?
        {
            let mut tables = [const { None }; SHARED_SLOTS];
            for (i, table) in tables.iter_mut().enumerate() {
                *table = Some(Page::new(TABLE_PAGES + i as u64 * FRAME_SIZE)?);
            }
            let can_clear = card.can_clear(kind).map_err(|Late| Problem::Unsupported)?;
            card.shared = Some(Shared {
                kind,
                can_clear,
                tables: tables.map(|table| table.expect("made above")),
                done: 0,
                refused: 0,
                fence: 0,
            });
        }
        Ok(card)
    }

    /// Looks for the newest kind of virgl's commands that the card takes.
    fn find_set(&mut self) -> Result<Option<Kind>, Late> {
        let mut best = None;
        for i in 0..MOST_SETS {
            if !self.ask(Command::new(SET_INFO, &[i, 0]), HEADER + 16)? {
                break;
            }
            let [answer, set, version, size] =
                [0, HEADER, HEADER + 4, HEADER + 8].map(|at| self.info.get(at));
            if answer != DONE_WITH_SET_INFO || size == 0 {
                break;
            }
            if VIRGL_SETS.contains(&set) && best.is_none_or(|kind: Kind| kind.set < set) {
                best = Some(Kind { set, version, size });
            }
        }
        Ok(best)
    }

    /// Whether virgl has the command to clear a texture. The host needs a new enough OpenGL.
    fn can_clear(&mut self, kind: Kind) -> Result<bool, Late> {
        /// Where the second set has its bits, and the one for this.
        const BITS: usize = 392;
        const CLEAR_TEXTURE: u32 = 1 << 30;
        let length = (HEADER + kind.size as usize).min(FRAME_SIZE as usize);
        if kind.set != 2 || length < HEADER + BITS + 4 {
            return Ok(false);
        }
        self.ask(Command::new(GET_SET, &[kind.set, kind.version]), length)?;
        let is_there = self.info.get(0) == DONE_WITH_SET;
        Ok(is_there && self.info.get(HEADER + BITS) & CLEAR_TEXTURE != 0)
    }

    /// Whether it can keep a downloaded program from seeing what is left of others.
    pub fn is_for_downloads(&self) -> bool {
        self.shared.as_ref().is_some_and(|shared| shared.can_clear)
    }

    /// Which 3D commands it takes, if any.
    pub fn kind(&self) -> Option<Kind> {
        self.shared.as_ref().map(|shared| shared.kind)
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

    /// Looks what the card has done. Returns whether it understood what the driver itself
    /// asked for, if it was that.
    fn look(&mut self) -> Option<bool> {
        let (slot, _) = self.ring.take_done()?;
        let answer = self.commands.get(slot * SLOT + COMMAND_ROOM);
        let good = (DONE..PROBLEMS).contains(&answer);
        if slot < OWN_SLOTS {
            return Some(good);
        }
        if let Some(shared) = &mut self.shared {
            shared.done |= 1 << slot;
            shared.refused |= u32::from(!good) << slot;
        }
        Some(true)
    }

    /// Waits until the card has done everything that the driver itself asked for. Returns
    /// whether it understood all of it.
    fn finish(&mut self) -> Result<bool, Late> {
        let start = clock();
        let mut good = true;
        while self.ring.busy() & ((1 << OWN_SLOTS) - 1) != 0 {
            if let Some(this) = self.look() {
                good &= this;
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
            assert!(slot < OWN_SLOTS);
            self.start(slot, command);
        }
        self.ring.notify();
        self.finish()
    }

    /// Puts a command where the card can read it. Returns that place, and the one for the
    /// answer.
    fn put(&mut self, slot: usize, command: Command) -> [Part; 2] {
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
        [first, answer]
    }

    /// Gives the card a command. It may only look after a notification.
    fn start(&mut self, slot: usize, command: Command) {
        let parts = self.put(slot, command);
        // SAFETY: both are in the page for commands.
        unsafe { self.ring.send(slot, parts) };
    }

    /// Asks something with a longer answer, which goes to the page for that.
    fn ask(&mut self, command: Command, length: usize) -> Result<bool, Late> {
        self.finish()?;
        self.info.put(0, 0);
        let [command, _] = self.put(0, command);
        // Where `finish` looks, because this answer goes elsewhere.
        self.commands.put(COMMAND_ROOM, DONE);
        let answer = Part {
            address: self.info.physical,
            length: length as u32,
            device_writes: true,
        };
        self.run_one(command, answer)?;
        Ok((DONE..PROBLEMS).contains(&self.info.get(0)))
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
        self.ask(Command::new(DISPLAY_INFO, &[]), INFO_SIZE)?;
        // The first screen: its place, its size, and whether it's on.
        let [width, height, on] = [8, 12, 16].map(|at| self.info.get(HEADER + at));
        let is_there = self.info.get(0) == DONE_WITH_INFO && on != 0;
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
        let length = put_list(&self.list, number, pieces);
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

impl Card {
    /// Shows a part of a program's resource, which is on the card already. Switches to it
    /// before if `switch` says so.
    pub fn show(
        &mut self,
        number: u32,
        (width, height): (u32, u32),
        area: Area,
        switch: bool,
    ) -> Result<bool, Late> {
        let show = Command::new(SHOW, &[0, 0, width, height, 0, number]);
        let [x, y] = [area.left, area.top].map(u32::from);
        let [w, h] = [area.right - area.left, area.bottom - area.top].map(u32::from);
        let flush = Command::new(FLUSH, &[x, y, w, h, number, 0]);
        self.run(switch.then_some(show).into_iter().chain([flush]))
    }
}

/// Writes the command that tells the card where a picture or a resource is in our memory.
/// Returns how long it is.
fn put_list(page: &Page, number: u32, pieces: &Pieces) -> usize {
    let list = &pieces.list[..pieces.count];
    let head = Command::new(ATTACH, &[number, list.len() as u32]);
    let pieces = list
        .iter()
        .flat_map(|(start, length)| [*start as u32, (*start >> 32) as u32, *length, 0]);
    let words = head.words[..head.length].iter().copied().chain(pieces);
    let mut length = 0;
    for word in words {
        page.put(length, word);
        length += 4;
    }
    length
}

/// Commands for programs. They only start here, and [`Card::take_done`] says when the card is
/// done. The callers have looked with [`Card::free_slots`] whether there are enough slots, and
/// call [`Card::notify`] at the end. Without 3D commands, there are none.
impl Card {
    /// The slots that nobody uses.
    fn free(&self) -> u32 {
        const ALL: u32 = !((1 << OWN_SLOTS) - 1);
        let done = self.shared.as_ref().map_or(ALL, |shared| shared.done);
        ALL & !(self.ring.busy() as u32) & !done
    }

    pub fn free_slots(&self) -> usize {
        self.free().count_ones() as usize
    }

    fn slot(&self) -> usize {
        let slot = self.free().trailing_zeros() as usize;
        assert!(slot < slots(2), "the caller has looked");
        slot
    }

    fn table(&self, slot: usize) -> &Page {
        let shared = self.shared.as_ref().expect("only then are there slots");
        &shared.tables[slot - OWN_SLOTS]
    }

    pub fn notify(&self) {
        self.ring.notify();
    }

    /// Returns a slot that is free again, and whether the card understood the command.
    pub fn take_done(&mut self) -> Option<(Slot, bool)> {
        while self.look().is_some() {}
        let shared = self.shared.as_mut()?;
        let slot = shared.done.trailing_zeros();
        if slot == u32::BITS {
            return None;
        }
        shared.done &= !(1 << slot);
        let refused = shared.refused & 1 << slot != 0;
        shared.refused &= !(1 << slot);
        Some((Slot(slot as usize - OWN_SLOTS), !refused))
    }

    fn start_shared(&mut self, command: Command) -> Slot {
        let slot = self.slot();
        self.start(slot, command);
        Slot(slot - OWN_SLOTS)
    }

    /// The same with more memory, that the card reads after the command, or writes after the
    /// answer.
    fn start_with(&mut self, command: Command, pieces: &Pieces, bytes: u64, writes: bool) -> Slot {
        let slot = self.slot();
        let [first, mut answer] = self.put(slot, command);
        if writes {
            // What the pieces get comes right after the header.
            answer.length = HEADER as u32;
        }
        let mut left = bytes;
        let more = pieces.list[..pieces.count].iter().map_while(|piece| {
            let length = u64::from(piece.1).min(left);
            left -= length;
            (length > 0).then_some(Part {
                address: piece.0,
                length: length as u32,
                device_writes: writes,
            })
        });
        // The parts that the card writes come last.
        let (before, after) = if writes {
            (Some(answer), None)
        } else {
            (None, Some(answer))
        };
        let parts = [first].into_iter().chain(before).chain(more).chain(after);
        let mut parts = parts.peekable();
        let table = self.table(slot);
        let mut count = 0;
        while let Some(part) = parts.next() {
            let entry = Ring::<2>::table_entry(count, part, parts.peek().is_none());
            for (i, word) in entry.into_iter().enumerate() {
                table.put(16 * count + 4 * i, word);
            }
            count += 1;
        }
        let table = table.physical;
        // SAFETY: the pieces are frames that a program shares with the card, and they stay
        // mapped here until it's done. The rest is in the driver's pages.
        unsafe { self.ring.send_table(slot, table, count) };
        Slot(slot - OWN_SLOTS)
    }

    pub fn start_context(&mut self, context: u32) -> Slot {
        const NAME: &[u8] = b"minux";
        // The length of the name, the kind of the context, and 64 bytes for the name.
        let mut words = [0; 18];
        words[0] = NAME.len() as u32;
        for (i, byte) in NAME.iter().enumerate() {
            words[2 + i / 4] |= u32::from(*byte) << (8 * (i % 4));
        }
        self.start_shared(Command::new(CONTEXT_CREATE, &words).in_context(context))
    }

    pub fn start_end_of_context(&mut self, context: u32) -> Slot {
        self.start_shared(Command::new(CONTEXT_DESTROY, &[]).in_context(context))
    }

    /// Makes a resource for one context, and tells the card where it is in our memory. This
    /// takes [`Self::RESOURCE_SLOTS`].
    pub fn start_resource(
        &mut self,
        context: u32,
        number: u32,
        shape: Shape,
        pieces: &Pieces,
    ) -> [Option<Slot>; Self::RESOURCE_SLOTS] {
        let Shape {
            target,
            format,
            bind,
            width,
            height,
            depth,
            layers,
            last_level,
            samples,
            flags,
        } = shape;
        let words = [
            number,
            target.into(),
            format.into(),
            bind,
            width,
            height.into(),
            depth.into(),
            layers.into(),
            last_level.into(),
            samples.into(),
            flags.into(),
            0,
        ];
        let made = self.start_shared(Command::new(CREATE_3D, &words));
        let memory = (!pieces.is_empty()).then(|| {
            let slot = self.slot();
            let table = self.table(slot);
            let length = put_list(table, number, pieces);
            let command = Part {
                address: table.physical,
                length: length as u32,
                device_writes: false,
            };
            let [_, answer] = self.put(slot, Command::new(ATTACH, &[]));
            // SAFETY: both are in the driver's pages.
            unsafe { self.ring.send(slot, [command, answer]) };
            Slot(slot - OWN_SLOTS)
        });
        let attach = Command::new(CONTEXT_ATTACH, &[number, 0]).in_context(context);
        [Some(made), memory, Some(self.start_shared(attach))]
    }

    pub const RESOURCE_SLOTS: usize = 3;

    /// Starts commands of the driver in a program's context.
    pub fn start_cleaning(&mut self, context: u32, commands: &[u32]) -> Slot {
        let slot = self.slot();
        let table = self.table(slot);
        let head = Command::new(SUBMIT, &[4 * commands.len() as u32, 0]).in_context(context);
        let words = head.words[..head.length].iter().chain(commands);
        let mut length = 0;
        for word in words {
            table.put(length, *word);
            length += 4;
        }
        let command = Part {
            address: table.physical,
            length: length as u32,
            device_writes: false,
        };
        let [_, answer] = self.put(slot, Command::new(SUBMIT, &[]));
        // SAFETY: both are in the driver's pages.
        unsafe { self.ring.send(slot, [command, answer]) };
        Slot(slot - OWN_SLOTS)
    }

    /// Lets another context use a resource as well, or not any more.
    pub fn start_lending(&mut self, context: u32, number: u32, starts: bool) -> Slot {
        let kind = if starts {
            CONTEXT_ATTACH
        } else {
            CONTEXT_DETACH
        };
        self.start_shared(Command::new(kind, &[number, 0]).in_context(context))
    }

    /// Lets the card forget where a resource is in our memory. It keeps the rest.
    pub fn start_detaching(&mut self, number: u32) -> Slot {
        self.start_shared(Command::new(DETACH, &[number, 0]))
    }

    /// Lets the card forget a resource, also where it is in our memory.
    pub fn start_forgetting(&mut self, number: u32) -> Slot {
        self.start_shared(Command::new(DESTROY, &[number, 0]))
    }

    /// Copies a part of a resource.
    pub fn start_copy(&mut self, context: u32, part: gpu3d::Part, to_card: bool) -> Slot {
        let kind = if to_card { TO_CARD_3D } else { FROM_CARD_3D };
        let words = [
            part.x,
            part.y.into(),
            part.z.into(),
            part.width,
            part.height.into(),
            part.depth.into(),
            part.offset,
            0,
            part.resource,
            part.level.into(),
            part.stride,
            part.layer_stride,
        ];
        self.start_shared(Command::new(kind, &words).in_context(context))
    }

    /// Starts a program's own commands. They can only name resources of that context.
    /// Returns nothing if there can be no more fences right now.
    pub fn start_commands(&mut self, context: u32, pieces: &Pieces, bytes: u64) -> Option<Slot> {
        let is_idle = self.free_slots() == SHARED_SLOTS;
        let shared = self.shared.as_mut()?;
        // The card says that it's done with all lower numbers, so they can only start over
        // when there are none. It also counts with a sign.
        if shared.fence == i32::MAX as u32 {
            if !is_idle {
                return None;
            }
            shared.fence = 0;
        }
        shared.fence += 1;
        let command = Command::new(SUBMIT, &[bytes as u32, 0]);
        let command = command.in_context(context).with_fence(shared.fence);
        Some(self.start_with(command, pieces, bytes, false))
    }

    /// Writes what the card can do to memory.
    pub fn start_description(&mut self, pieces: &Pieces) -> Slot {
        let kind = self.kind().expect("only then are there slots");
        let command = Command::new(GET_SET, &[kind.set, kind.version]);
        self.start_with(command, pieces, kind.size.into(), true)
    }
}
