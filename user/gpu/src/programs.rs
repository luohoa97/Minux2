//! The programs that use the card's 3D commands. Each has a context on the card, which only
//! knows its own resources. What a program asks for here can only name its own memory and
//! resources, and never waits for the card.
//!
//! The frames are the programs' own. This has them mapped, so that nothing else can end up
//! in them while the card could still use them. When a program ends, this lets the card
//! forget its resources, and then lets go of them.

use abi::{Error, FRAME_SIZE, access, rights};
use rt::{
    Message, Notification, clock,
    gpu3d::{
        BUSY, CONNECT, DESCRIBE, FORGET, FROM_CARD, IS_DONE, LEAVE, MAKE, MAY_DRAW, MOST_AT_ONCE,
        MOST_PAGES, MOST_RESOURCES, NO_CARD, OK, Part, REFUSED, RUN, SHARE, Shape, TAKE_BACK,
        TO_CARD,
    },
    loader::add_tables,
    object::{copy, delete, frame_address, make, map, unmap},
    pool::Supply,
};

use crate::{
    DMA, ENDPOINT, Failure, SPACE,
    card::{Card, Pieces, SHARED_SLOTS, Slot},
};

/// How many programs can be connected at once.
const MAX_PROGRAMS: usize = 16;

/// How many slots one of them can have at a time, so that the others get some too.
const MOST_SLOTS: usize = SHARED_SLOTS / 2;

/// Where all this is. Nothing else in this program uses addresses from here on. Each program
/// has [`ROOM`], with its frames at the start.
const START: u64 = 0x20_0000_0000;
const ROOM: u64 = 1 << 30;
const ADDRESSES: u64 = 1 << 29;
const RESOURCES: u64 = 3 << 28;
const _: () = assert!(MOST_PAGES * FRAME_SIZE <= ADDRESSES);

/// Marks the badge of a connection. The lowest byte says which program it is, and the rest
/// is a number that no other connection ever has.
const CONNECTION: u64 = 1 << 63;

/// How often to look for programs that are gone, in milliseconds.
const CHECK_EVERY: u64 = 500;

pub fn is_for_programs(badge: u64) -> bool {
    badge == MAY_DRAW || badge & CONNECTION != 0
}

/// The answer to a program: the label, the words, and maybe a new capability to hand over.
pub type Answer = (Message, Option<u64>);

/// A list in memory that only gets there, page by page, once it's used. It stays there for
/// the next program.
struct Table<T> {
    start: u64,
    /// Bits of the pages that are there.
    pages: u64,
    kind: core::marker::PhantomData<T>,
}

impl<T: Copy + Default> Table<T> {
    const PER_PAGE: usize = FRAME_SIZE as usize / size_of::<T>();

    const fn new(start: u64) -> Self {
        Self {
            start,
            pages: 0,
            kind: core::marker::PhantomData,
        }
    }

    fn place(&self, i: usize) -> *mut T {
        let page = (i / Self::PER_PAGE) as u64;
        let address = self.start + page * FRAME_SIZE;
        // SAFETY: both are in the addresses for this table.
        unsafe { (address as *mut T).add(i % Self::PER_PAGE) }
    }

    fn has(&self, i: usize) -> bool {
        self.pages & 1 << (i / Self::PER_PAGE) != 0
    }

    fn get(&self, i: usize) -> T {
        if !self.has(i) {
            return T::default();
        }
        // SAFETY: the page is there, and only this uses it. All bytes in it were zeros, or
        // came from `set`.
        unsafe { self.place(i).read() }
    }

    fn set(&mut self, i: usize, value: T, supply: &Supply) -> Result<(), Error> {
        if !self.has(i) {
            let frame = make(supply, abi::kind::FRAME)?;
            let page = (i / Self::PER_PAGE) as u64;
            map_shared(frame, self.start + page * FRAME_SIZE, supply, true)?;
            delete(frame)?;
            self.pages |= 1 << page;
        }
        // SAFETY: as above.
        unsafe { self.place(i).write(value) };
        Ok(())
    }
}

/// Maps a frame at an address that nothing uses.
fn map_shared(frame: u64, address: u64, supply: &Supply, writable: bool) -> Result<(), Error> {
    let access = if writable {
        access::READ_WRITE
    } else {
        access::READ
    };
    // SAFETY: the callers have an address in the room for one program, and know that nothing
    // is there. There are never references to it.
    let map = || unsafe { map(SPACE, frame, address, access) };
    match map() {
        Err(Error::NoPageTable) => {
            add_tables(supply, SPACE, address)?;
            map()
        }
        result => result,
    }
}

/// Pages one after another.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Range {
    first: u32,
    count: u32,
}

impl Range {
    fn new(first: u64, count: u64) -> Option<Self> {
        let end = first.checked_add(count)?;
        (end <= MOST_PAGES).then_some(Self {
            first: first as u32,
            count: count as u32,
        })
    }

    fn overlaps(self, other: Self) -> bool {
        let (end, other_end) = (self.first + self.count, other.first + other.count);
        self.count > 0 && other.count > 0 && self.first < other_end && other.first < end
    }
}

/// A resource, or a place for one.
#[derive(Clone, Copy, Default)]
struct Resource {
    state: Stage,
    range: Range,
}

/// The first one has to be all zeros, as new memory is.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
#[repr(u32)]
enum Stage {
    #[default]
    Free = 0,
    Used = 1,
    /// The card still has to forget it.
    Going = 2,
}

/// What the card does in a slot.
#[derive(Clone, Copy)]
struct Work {
    program: usize,
    number: u64,
    /// The memory that it uses, other than that of resources.
    range: Range,
    /// The place of the resource that is gone after it.
    forgets: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Connected,
    /// The program ended, but the card may still have its resources.
    Leaving,
    /// Now the card only has its context.
    Ending,
}

struct Program {
    state: State,
    badge: u64,
    /// For news. It's gone when the program is.
    notification: Notification,
    /// Whether it waits for something.
    wants_news: bool,
    /// How many slots it has.
    busy: usize,
    /// How often the card refused something.
    refused: u64,
    /// The physical address of each frame, divided by [`FRAME_SIZE`], or 0.
    addresses: Table<u32>,
    /// No page after this many is mapped.
    end: u64,
    resources: Table<Resource>,
    /// No resource after this many places is there.
    places: usize,
}

pub struct Programs {
    programs: [Program; MAX_PROGRAMS],
    work: [Option<Work>; SHARED_SLOTS],
    connections: u64,
    last_number: u64,
    next_check: u64,
    /// Too large for the stack.
    pieces: Pieces,
    supply: Option<Supply>,
}

impl Programs {
    pub const EMPTY: Self = Self {
        programs: {
            let mut programs = [const {
                Program {
                    state: State::Free,
                    badge: 0,
                    notification: Notification(0),
                    wants_news: false,
                    busy: 0,
                    refused: 0,
                    addresses: Table::new(0),
                    end: 0,
                    resources: Table::new(0),
                    places: 0,
                }
            }; MAX_PROGRAMS];
            let mut i = 0;
            while i < MAX_PROGRAMS {
                let start = START + i as u64 * ROOM;
                programs[i].addresses.start = start + ADDRESSES;
                programs[i].resources.start = start + RESOURCES;
                i += 1;
            }
            programs
        },
        work: [None; SHARED_SLOTS],
        connections: 0,
        last_number: 0,
        next_check: 0,
        pieces: Pieces::EMPTY,
        supply: None,
    };

    /// Tables for the programs get their memory from `supply`.
    pub fn set_up(&mut self, supply: Supply) {
        self.supply = Some(supply);
        // Programs keep their old connections when this one restarts. Those must not work
        // for anyone else, so the numbers never start over: there can't be that many within a
        // millisecond.
        self.connections = clock() << 16;
    }

    /// How long this can wait for calls, in milliseconds. The card doesn't say when it's done,
    /// because it shares its interrupt line with other devices.
    pub fn patience(&self) -> Option<u32> {
        let is_there = |state| self.programs.iter().any(|p| p.state == state);
        if self.work.iter().any(Option::is_some)
            || is_there(State::Leaving)
            || is_there(State::Ending)
        {
            Some(1)
        } else {
            is_there(State::Connected).then_some(CHECK_EVERY as u32)
        }
    }

    /// Finds out what the card has done and which programs have ended, and lets go of what
    /// is over.
    pub fn look(&mut self, card: &mut Card) -> Result<(), Error> {
        while let Some((Slot(slot), good)) = card.take_done() {
            let work = self.work[slot].take().expect("it started something");
            let program = &mut self.programs[work.program];
            program.busy -= 1;
            program.refused += u64::from(!good);
            if let Some(i) = work.forgets {
                let supply = self.supply.as_ref().expect("set up before");
                program.resources.set(i, Resource::default(), supply)?;
            }
            if program.wants_news && program.state == State::Connected {
                program.wants_news = false;
                // It may be gone, which is found out below.
                let _ = program.notification.notify();
            }
        }
        if clock() >= self.next_check {
            self.next_check = clock() + CHECK_EVERY;
            for program in &mut self.programs {
                // Setting no new bits could wake it for nothing, but that's harmless.
                if program.state == State::Connected && program.notification.notify().is_err() {
                    program.state = State::Leaving;
                    delete(program.notification.0)?;
                }
            }
        }
        for i in 0..MAX_PROGRAMS {
            if matches!(self.programs[i].state, State::Leaving | State::Ending) {
                self.leave(i, card)?;
            }
        }
        Ok(())
    }

    /// Lets the card forget what a program had, as far as that's possible now.
    fn leave(&mut self, i: usize, card: &mut Card) -> Result<(), Error> {
        if self.programs[i].state == State::Leaving {
            while self.programs[i].places > 0 {
                let place = self.programs[i].places - 1;
                match self.programs[i].resources.get(place).state {
                    Stage::Free => self.programs[i].places -= 1,
                    // Later.
                    Stage::Going => break,
                    Stage::Used if card.free_slots() == 0 => break,
                    Stage::Used => {
                        self.forget(i, place, card)?;
                    }
                }
            }
            let program = &self.programs[i];
            if program.places > 0 || program.busy > 0 || card.free_slots() == 0 {
                return Ok(());
            }
            self.programs[i].state = State::Ending;
            let slot = card.start_end_of_context(context(i));
            card.notify();
            self.add_work(slot, i, Range::default(), None);
        } else if self.programs[i].busy == 0 {
            let program = &mut self.programs[i];
            let supply = self.supply.as_ref().expect("set up before");
            for page in 0..program.end {
                program.let_go(i, page, supply)?;
            }
            program.end = 0;
            program.state = State::Free;
        }
        Ok(())
    }

    /// Writes down what the card does. Returns its number.
    fn add_work(
        &mut self,
        Slot(slot): Slot,
        program: usize,
        range: Range,
        forgets: Option<usize>,
    ) -> u64 {
        self.last_number += 1;
        self.programs[program].busy += 1;
        self.work[slot] = Some(Work {
            program,
            number: self.last_number,
            range,
            forgets,
        });
        self.last_number
    }

    fn forget(&mut self, i: usize, place: usize, card: &mut Card) -> Result<u64, Error> {
        let program = &mut self.programs[i];
        let resource = Resource {
            state: Stage::Going,
            ..program.resources.get(place)
        };
        let supply = self.supply.as_ref().expect("set up before");
        program.resources.set(place, resource, supply)?;
        let slot = card.start_forgetting(number_of(i, place));
        card.notify();
        Ok(self.add_work(slot, i, Range::default(), Some(place)))
    }

    /// Answers a call, whose badge [`is_for_programs`]. Takes the capability if it needs it.
    pub fn answer(
        &mut self,
        badge: u64,
        Message { label, words }: Message,
        capability: &mut Option<u64>,
        card: Option<&mut Card>,
    ) -> Answer {
        let answer = |label, words| Message { label, words };
        let Some(card) = card.filter(|card| card.kind().is_some()) else {
            return (answer(NO_CARD, [0; 4]), None);
        };
        let result = if badge == MAY_DRAW {
            match (label, capability.take()) {
                (CONNECT, Some(news)) => self.connect(Notification(news), card),
                (_, other) => {
                    *capability = other;
                    Err(Failure::Refused)
                }
            }
        } else {
            let is_it = |p: &Program| p.state == State::Connected && p.badge == badge;
            match self.programs.iter().position(is_it) {
                Some(i) => self
                    .answer_program(i, label, words, *capability, card)
                    .map(|words| (words, None)),
                None => Err(Failure::Refused),
            }
        };
        match result {
            Ok((words, send)) => (answer(OK, words), send),
            Err(Failure::Refused) => (answer(REFUSED, [0; 4]), None),
            Err(Failure::Busy) => (answer(BUSY, [0; 4]), None),
        }
    }

    fn connect(
        &mut self,
        notification: Notification,
        card: &mut Card,
    ) -> Result<([u64; 4], Option<u64>), Failure> {
        let kind = card.kind().ok_or(Failure::Refused)?;
        let free = self.programs.iter().position(|p| p.state == State::Free);
        let Some(i) = free.filter(|_| card.free_slots() > 0) else {
            // Maybe some have just ended.
            self.next_check = 0;
            delete(notification.0)?;
            return Err(Failure::Busy);
        };
        self.connections += 1;
        let badge = CONNECTION | self.connections << 8 | i as u64;
        let connection = match copy(ENDPOINT, rights::SEND | rights::GRANT, badge) {
            Ok(connection) => connection,
            Err(error) => {
                delete(notification.0)?;
                return Err(error.into());
            }
        };
        let program = &mut self.programs[i];
        program.state = State::Connected;
        program.badge = badge;
        program.notification = notification;
        program.wants_news = false;
        program.refused = 0;
        let slot = card.start_context(context(i));
        card.notify();
        self.add_work(slot, i, Range::default(), None);
        let words = [kind.set, kind.version, kind.size, 0].map(u64::from);
        Ok((words, Some(connection)))
    }

    fn answer_program(
        &mut self,
        i: usize,
        label: u64,
        words: [u64; 4],
        capability: Option<u64>,
        card: &mut Card,
    ) -> Result<[u64; 4], Failure> {
        let slots = match label {
            SHARE | TAKE_BACK | IS_DONE | LEAVE => 0,
            MAKE => Card::RESOURCE_SLOTS,
            _ => 1,
        };
        if card.free_slots() < slots || self.programs[i].busy + slots > MOST_SLOTS {
            return Err(Failure::Busy);
        }
        let one = |number| Ok([number, 0, 0, 0]);
        match label {
            SHARE => {
                let frame = capability.ok_or(Failure::Refused)?;
                self.share(i, words[0], frame).map(|()| [0; 4])
            }
            TAKE_BACK => self.take_back(i, words[0], words[1]).map(|()| [0; 4]),
            MAKE => {
                let [a, b, c, pages] = words;
                let range = Range::new(pages >> 32, u64::from(pages as u32));
                let range = range.ok_or(Failure::Refused)?;
                self.make(i, Shape::from_words([a, b, c]), range, card)
                    .and_then(|number| one(number.into()))
            }
            FORGET => {
                let place = self.place_of(i, words[0])?;
                one(self.forget(i, place, card)?)
            }
            TO_CARD | FROM_CARD => {
                let part = Part::from_words(words);
                self.place_of(i, part.resource.into())?;
                let slot = card.start_copy(context(i), part, label == TO_CARD);
                card.notify();
                one(self.add_work(slot, i, Range::default(), None))
            }
            RUN => {
                let [page, bytes, ..] = words;
                // The card counts in words of 4 bytes.
                if bytes == 0 || bytes > MOST_AT_ONCE * FRAME_SIZE || bytes % 4 != 0 {
                    return Err(Failure::Refused);
                }
                let range = self.find_pieces(i, Range::new(page, bytes.div_ceil(FRAME_SIZE)))?;
                let slot = card.start_commands(context(i), &self.pieces, bytes);
                let slot = slot.ok_or(Failure::Busy)?;
                card.notify();
                one(self.add_work(slot, i, range, None))
            }
            DESCRIBE => {
                let kind = card.kind().ok_or(Failure::Refused)?;
                let pages = u64::from(kind.size).div_ceil(FRAME_SIZE);
                let range = self.find_pieces(i, Range::new(words[0], pages))?;
                let slot = card.start_description(&self.pieces);
                card.notify();
                one(self.add_work(slot, i, range, None))
            }
            IS_DONE => {
                let mut busy = self.work.iter().flatten();
                // Numbers of other programs say nothing about them.
                let is_busy = busy.any(|w| w.program == i && w.number == words[0]);
                let program = &mut self.programs[i];
                program.wants_news |= is_busy;
                Ok([u64::from(!is_busy), program.refused, 0, 0])
            }
            LEAVE => {
                let program = &mut self.programs[i];
                program.state = State::Leaving;
                delete(program.notification.0)?;
                Ok([0; 4])
            }
            _ => Err(Failure::Refused),
        }
    }

    fn share(&mut self, i: usize, page: u64, frame: u64) -> Result<(), Failure> {
        let program = &mut self.programs[i];
        if page >= MOST_PAGES || program.addresses.get(page as usize) != 0 {
            return Err(Failure::Refused);
        }
        let supply = self.supply.as_ref().expect("set up before");
        // This also makes sure that the program itself could write there.
        let physical = frame_address(DMA, frame)? / FRAME_SIZE;
        let physical = u32::try_from(physical).map_err(|_| Failure::Refused)?;
        // First, so that there is room for its address.
        program.addresses.set(page as usize, 0, supply)?;
        map_shared(frame, address(i, page), supply, false)?;
        program.addresses.set(page as usize, physical, supply)?;
        program.end = program.end.max(page + 1);
        Ok(())
    }

    fn take_back(&mut self, i: usize, first: u64, count: u64) -> Result<(), Failure> {
        let range = Range::new(first, count).ok_or(Failure::Refused)?;
        let mut work = self.work.iter().flatten();
        if work.any(|work| work.program == i && work.range.overlaps(range)) {
            return Err(Failure::Busy);
        }
        let program = &mut self.programs[i];
        for place in 0..program.places {
            let resource = program.resources.get(place);
            if resource.state != Stage::Free && resource.range.overlaps(range) {
                return Err(match resource.state {
                    Stage::Going => Failure::Busy,
                    _ => Failure::Refused,
                });
            }
        }
        let supply = self.supply.as_ref().expect("set up before");
        for page in first..(first + count).min(program.end) {
            program.let_go(i, page, supply)?;
        }
        Ok(())
    }

    /// Finds out where some pages are, for the card. All of them must be there.
    fn find_pieces(&mut self, i: usize, range: Option<Range>) -> Result<Range, Failure> {
        let range = range.ok_or(Failure::Refused)?;
        self.pieces.clear();
        for page in range.first..range.first + range.count {
            let physical = u64::from(self.programs[i].addresses.get(page as usize));
            if physical == 0 || !self.pieces.add(physical * FRAME_SIZE) {
                return Err(Failure::Refused);
            }
        }
        Ok(range)
    }

    fn make(
        &mut self,
        i: usize,
        shape: Shape,
        range: Range,
        card: &mut Card,
    ) -> Result<u32, Failure> {
        self.find_pieces(i, Some(range))?;
        let program = &mut self.programs[i];
        let mut places = 0..MOST_RESOURCES;
        let place = places.find(|i| program.resources.get(*i).state == Stage::Free);
        let place = place.ok_or(Failure::Refused)?;
        let resource = Resource {
            state: Stage::Used,
            range,
        };
        let supply = self.supply.as_ref().expect("set up before");
        program.resources.set(place, resource, supply)?;
        program.places = program.places.max(place + 1);
        let number = number_of(i, place);
        let slots = card.start_resource(context(i), number, shape, &self.pieces);
        card.notify();
        for slot in slots.into_iter().flatten() {
            // The resource itself keeps its memory.
            self.add_work(slot, i, Range::default(), None);
        }
        Ok(number)
    }

    /// The place of a resource by its number, if it's this program's.
    fn place_of(&self, i: usize, number: u64) -> Result<usize, Failure> {
        let place = number as usize % MOST_RESOURCES;
        let is_its = number == u64::from(number_of(i, place));
        let resource = self.programs[i].resources.get(place);
        if !is_its || resource.state != Stage::Used {
            return Err(Failure::Refused);
        }
        Ok(place)
    }
}

impl Program {
    /// Lets go of a frame, if it's there. The card must not use it any more.
    fn let_go(&mut self, i: usize, page: u64, supply: &Supply) -> Result<(), Error> {
        if self.addresses.get(page as usize) != 0 {
            // SAFETY: nothing here ever reads it.
            unsafe { unmap(SPACE, address(i, page)) }?;
            self.addresses.set(page as usize, 0, supply)?;
        }
        Ok(())
    }
}

/// Where a program's frame is mapped.
fn address(program: usize, page: u64) -> u64 {
    START + program as u64 * ROOM + page * FRAME_SIZE
}

/// What the card calls a program. 0 is the driver itself.
fn context(program: usize) -> u32 {
    program as u32 + 1
}

/// What the card calls a resource. The screen's pictures have other numbers, see
/// [`FIRST_PICTURE`].
fn number_of(program: usize, place: usize) -> u32 {
    (context(program) as usize * MOST_RESOURCES + place) as u32
}

/// The numbers of pictures for the screen start here.
pub const FIRST_PICTURE: u32 = 1 << 24;
const _: () = assert!((MAX_PROGRAMS + 1) * MOST_RESOURCES <= FIRST_PICTURE as usize);
