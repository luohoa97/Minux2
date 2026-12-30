//! The programs that use the card's 3D commands. Each has a context on the card, which only
//! knows its own resources. What a program asks for here can only name its own memory and
//! resources, and never waits for the card.
//!
//! The frames are the programs' own. This has them mapped, so that nothing else can end up
//! in them while the card could still use them. When a program ends, this lets the card
//! forget its resources, and then lets go of them.
//!
//! Downloaded programs get clean resources, and only some of the connections and of the card's
//! memory, see [`gpu_core`].
//!
//! A program can hand over a resource. For everyone who took it, there is a [`Loan`], and the
//! card keeps the resource as long as there is one. If a program names a resource that is
//! gone, the card ignores that program from then on, so an owner must not be able to take it
//! away from the compositor.

use abi::{Error, FRAME_SIZE, access, rights};
use gpu_core::{Cleaning, MOST_BYTES};
use rt::{
    Message, Notification, clock,
    gpu::Area,
    gpu3d::{
        BUSY, CONNECT, DESCRIBE, DOWNLOAD, EXPECT, FOR_DOWNLOAD, FORGET, FROM_CARD, GIVE,
        HAND_OVER, HANDED_OVER, IS_DONE, LEAVE, MAKE, MAY_DRAW, MOST_AT_ONCE, MOST_PAGES,
        MOST_RESOURCES, NO_CARD, OK, Part, REFUSED, RUN, SHARE, Shape, TAKE_BACK, TO_CARD,
    },
    loader::add_tables,
    object::{copy, delete, frame_address, make, map, unmap},
    pool::Supply,
    random,
};

use crate::{
    DMA, ENDPOINT, Failure, SPACE,
    card::{Card, Pieces, SHARED_SLOTS, Slot},
};

/// How many programs can be connected at once.
const MAX_PROGRAMS: usize = 16;

/// How many of them one downloaded program can have, and all of them together. The rest is for
/// the desktop and the system's own.
const MOST_EACH: usize = 4;
const MOST_FOR_DOWNLOADS: usize = 10;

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

/// How many resources can be lent at once, and how many of them can be from one program. A
/// window has up to four pictures.
const MOST_LOANS: usize = 512;
const MOST_LOANS_EACH: usize = 64;

/// The badge of a resource that was handed over has [`HANDED_OVER`], the card's number for it,
/// and above that a number that no other one ever has.
const NUMBER_BITS: u32 = 17;
const _: () = assert!((MAX_PROGRAMS + 1) * MOST_RESOURCES <= 1 << NUMBER_BITS);

pub fn is_for_programs(badge: u64) -> bool {
    badge == MAY_DRAW || badge & (CONNECTION | HANDED_OVER) != 0 || is_download(badge)
}

fn is_download(badge: u64) -> bool {
    badge & (CONNECTION | HANDED_OVER | MAY_DRAW) == 0 && badge & DOWNLOAD != 0
}

/// The answer to a program: the label, the words, and maybe a new capability to hand over,
/// with its rights.
pub type Answer = (Message, Option<Sent>);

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
    /// How many pages of the card's own memory it takes. Only known for downloaded programs.
    on_card: u32,
    range: Range,
    /// The number in the badge for whoever gets it, or 0 if it wasn't handed over.
    handed_over: u64,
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
    /// Its owner is done with it, but someone else isn't, and that one may even lend it to
    /// more connections of its own. It has no memory any more, only the size of what it had.
    Lent = 3,
}

/// Who took a resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Taker {
    Program(usize),
    Screen,
}

/// A capability in an answer, and the rights that it gets there.
type Sent = (u64, u8);

/// Someone who uses a resource of another program.
#[derive(Clone, Copy)]
struct Loan {
    owner: usize,
    place: usize,
    taker: Taker,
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
    /// How many are [`Stage::Lent`].
    lent: usize,
    /// What [`EXPECT`] returned, until someone uses it.
    ticket: Option<u64>,
    /// The badge that it connected with, if it's a downloaded program.
    download: Option<u64>,
    /// The sum of [`Resource::on_card`].
    on_card: u64,
}

pub struct Programs {
    programs: [Program; MAX_PROGRAMS],
    work: [Option<Work>; SHARED_SLOTS],
    loans: [Option<Loan>; MOST_LOANS],
    /// Whether a loan ended, so that something could be over for good.
    loan_ended: bool,
    /// What [`Self::expect_for_screen`] returned, until someone uses it.
    screen_ticket: Option<u64>,
    /// The resource that the screen shows, and whether the compositor is done with that.
    shown: Option<u32>,
    shown_is_over: bool,
    handed_over: u64,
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
                    lent: 0,
                    ticket: None,
                    download: None,
                    on_card: 0,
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
        loans: [None; MOST_LOANS],
        loan_ended: false,
        screen_ticket: None,
        shown: None,
        shown_is_over: false,
        handed_over: 0,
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
        self.handed_over = clock() << 12;
    }

    /// How long this can wait for calls, in milliseconds. The card doesn't say when it's done,
    /// because it shares its interrupt line with other devices.
    pub fn patience(&self) -> Option<u32> {
        let is_there = |state| self.programs.iter().any(|p| p.state == state);
        // Without that, only others can let it go on.
        let is_leaving = |p: &Program| p.state == State::Leaving && p.lent == 0;
        if self.work.iter().any(Option::is_some)
            || self.loan_ended
            || self.programs.iter().any(is_leaving)
            || is_there(State::Ending)
        {
            Some(1)
        } else {
            (is_there(State::Connected) || is_there(State::Leaving)).then_some(CHECK_EVERY as u32)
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
                program.on_card -= u64::from(program.resources.get(i).on_card);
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
        if self.loan_ended {
            self.end_lent(card)?;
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
            // Its context is over soon, and with that what the context could use.
            self.end_loans(|loan| loan.taker == Taker::Program(i));
            // The others can come after one that waits for someone else.
            let mut end = self.programs[i].places;
            while end > 0 {
                let place = end - 1;
                match self.programs[i].resources.get(place).state {
                    Stage::Free if end == self.programs[i].places => {
                        self.programs[i].places -= 1;
                    }
                    Stage::Used if card.free_slots() == 0 => break,
                    Stage::Used => {
                        self.forget(i, place, card)?;
                    }
                    // Later.
                    Stage::Free | Stage::Going | Stage::Lent => {}
                }
                end = place;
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

    /// Ends a resource for its owner, and for the card too once nobody else uses it. Its
    /// memory is free after what this starts.
    fn forget(&mut self, i: usize, place: usize, card: &mut Card) -> Result<u64, Error> {
        let mut loans = self.loans.iter().flatten();
        let is_lent = loans.any(|loan| (loan.owner, loan.place) == (i, place));
        let program = &mut self.programs[i];
        let old = program.resources.get(place);
        let resource = Resource {
            state: if is_lent { Stage::Lent } else { Stage::Going },
            range: match old.state {
                Stage::Lent => Range::default(),
                _ => old.range,
            },
            handed_over: if is_lent { old.handed_over } else { 0 },
            on_card: old.on_card,
        };
        let supply = self.supply.as_ref().expect("set up before");
        program.resources.set(place, resource, supply)?;
        program.lent -= usize::from(old.state == Stage::Lent);
        program.lent += usize::from(is_lent);
        let number = number_of(i, place);
        let (slot, range, forgets) = if is_lent {
            // Until that's done, the memory is still in use.
            (card.start_detaching(number), old.range, None)
        } else {
            (card.start_forgetting(number), Range::default(), Some(place))
        };
        card.notify();
        Ok(self.add_work(slot, i, range, forgets))
    }

    fn end_loans(&mut self, is_over: impl Fn(&Loan) -> bool) {
        for loan in &mut self.loans {
            if loan.as_ref().is_some_and(&is_over) {
                *loan = None;
                self.loan_ended = true;
            }
        }
    }

    /// Lets the card forget what only others used, and now nobody does.
    fn end_lent(&mut self, card: &mut Card) -> Result<(), Error> {
        for i in 0..MAX_PROGRAMS {
            let mut left = self.programs[i].lent;
            let mut place = 0;
            while left > 0 && place < self.programs[i].places {
                if self.programs[i].resources.get(place).state == Stage::Lent {
                    left -= 1;
                    let mut loans = self.loans.iter().flatten();
                    if !loans.any(|loan| (loan.owner, loan.place) == (i, place)) {
                        if card.free_slots() == 0 {
                            // The next look goes on.
                            return Ok(());
                        }
                        self.forget(i, place, card)?;
                    }
                }
                place += 1;
            }
        }
        self.loan_ended = false;
        Ok(())
    }

    /// Makes a capability for a resource.
    fn hand_over(&mut self, i: usize, number: u64) -> Result<u64, Failure> {
        let place = self.place_of(i, number)?;
        let program = &mut self.programs[i];
        let mut resource = program.resources.get(place);
        if resource.handed_over == 0 {
            self.handed_over += 1;
            resource.handed_over = self.handed_over;
            let supply = self.supply.as_ref().expect("set up before");
            program.resources.set(place, resource, supply)?;
        }
        let badge = HANDED_OVER | resource.handed_over << NUMBER_BITS | number;
        Ok(copy(ENDPOINT, rights::SEND | rights::GRANT, badge)?)
    }

    /// Lends the resource that a badge from [`Self::hand_over`] names.
    fn give(&mut self, badge: u64, ticket: u64, card: &mut Card) -> Result<[u64; 4], Failure> {
        let number = badge & ((1 << NUMBER_BITS) - 1);
        let owner = (number as usize / MOST_RESOURCES).checked_sub(1);
        let owner = owner
            .filter(|i| *i < MAX_PROGRAMS)
            .ok_or(Failure::Refused)?;
        let place = number as usize % MOST_RESOURCES;
        let resource = self.programs[owner].resources.get(place);
        let handed_over = (badge & !HANDED_OVER) >> NUMBER_BITS;
        // If the owner is done with it, someone who has it can still pass it on.
        let is_there = match resource.state {
            Stage::Used => self.programs[owner].state == State::Connected,
            Stage::Lent => true,
            Stage::Free | Stage::Going => false,
        };
        if !is_there || resource.handed_over != handed_over {
            return Err(Failure::Refused);
        }
        let taker = if self.screen_ticket == Some(ticket) {
            Taker::Screen
        } else {
            let is_it = |p: &Program| p.state == State::Connected && p.ticket == Some(ticket);
            let i = self.programs.iter().position(is_it);
            Taker::Program(i.ok_or(Failure::Refused)?)
        };
        let is_from_owner = |loan: &&Loan| loan.owner == owner;
        let is_same = |loan: &Loan| (loan.owner, loan.place, loan.taker) == (owner, place, taker);
        let is_there = taker == Taker::Program(owner) || self.loans.iter().flatten().any(is_same);
        if !is_there {
            if self.loans.iter().flatten().filter(is_from_owner).count() == MOST_LOANS_EACH {
                return Err(Failure::Refused);
            }
            let free = self.loans.iter().position(Option::is_none);
            let free = free.ok_or(Failure::Refused)?;
            if let Taker::Program(i) = taker {
                if card.free_slots() == 0 {
                    return Err(Failure::Busy);
                }
                let slot = card.start_lending(context(i), number as u32, true);
                card.notify();
                self.add_work(slot, i, Range::default(), None);
            }
            self.loans[free] = Some(Loan {
                owner,
                place,
                taker,
            });
        }
        match taker {
            Taker::Screen => self.screen_ticket = None,
            Taker::Program(i) => self.programs[i].ticket = None,
        }
        let bytes = u64::from(resource.range.count) * FRAME_SIZE;
        Ok([number, bytes, 0, 0])
    }

    /// Whether someone may use this resource of another program.
    fn is_lent_to(&self, taker: Taker, number: u64) -> bool {
        let mut loans = self.loans.iter().flatten();
        loans.any(|loan| loan.taker == taker && number == number_of(loan.owner, loan.place).into())
    }

    fn give_back(&mut self, i: usize, number: u64, card: &mut Card) -> u64 {
        let slot = card.start_lending(context(i), number as u32, false);
        card.notify();
        let work = self.add_work(slot, i, Range::default(), None);
        let is_it = |loan: &Loan| number == number_of(loan.owner, loan.place).into();
        self.end_loans(|loan| loan.taker == Taker::Program(i) && is_it(loan));
        work
    }

    /// Returns a number with which the screen can take a resource.
    pub fn expect_for_screen(&mut self) -> Result<u64, Failure> {
        let ticket = new_ticket()?;
        self.screen_ticket = Some(ticket);
        Ok(ticket)
    }

    /// Shows a resource that the screen took.
    pub fn show(
        &mut self,
        number: u64,
        size: (u32, u32),
        area: Area,
        card: &mut Card,
    ) -> Result<(), Failure> {
        let is_inside = u32::from(area.right) <= size.0 && u32::from(area.bottom) <= size.1;
        if !self.is_lent_to(Taker::Screen, number) || area.is_empty() || !is_inside {
            return Err(Failure::Refused);
        }
        let number = number as u32;
        if !card.show(number, size, area, self.shown != Some(number))? {
            return Err(Failure::Refused);
        }
        if self.shown != Some(number) {
            self.hide();
            self.shown = Some(number);
        }
        Ok(())
    }

    /// The screen shows something else now.
    pub fn hide(&mut self) {
        if let Some(old) = self.shown.take()
            && core::mem::take(&mut self.shown_is_over)
        {
            self.end_screen_loan(old.into());
        }
    }

    fn end_screen_loan(&mut self, number: u64) {
        let is_it = |loan: &Loan| number == number_of(loan.owner, loan.place).into();
        self.end_loans(|loan| loan.taker == Taker::Screen && is_it(loan));
    }

    pub fn is_shown(&self) -> bool {
        self.shown.is_some()
    }

    /// The compositor is done with a resource. The screen may still show it, until there is
    /// something else.
    pub fn forget_for_screen(&mut self, number: u64) -> Result<(), Failure> {
        if !self.is_lent_to(Taker::Screen, number) {
            return Err(Failure::Refused);
        }
        if self.shown.is_some_and(|shown| number == shown.into()) {
            self.shown_is_over = true;
        } else {
            self.end_screen_loan(number);
        }
        Ok(())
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
        let download = is_download(badge).then_some(badge);
        let result = if badge == MAY_DRAW && label == FOR_DOWNLOAD {
            if !card.is_for_downloads() {
                return (answer(NO_CARD, [0; 4]), None);
            }
            self.connections += 1;
            // Whoever starts the program may have to pass it on.
            let send = rights::SEND | rights::GRANT;
            copy(ENDPOINT, send, DOWNLOAD | self.connections)
                .map(|only| ([0; 4], Some((only, send))))
                .map_err(Failure::from)
        } else if badge == MAY_DRAW || download.is_some() {
            match (label, capability.take()) {
                (CONNECT, Some(news)) => self.connect(Notification(news), download, card),
                (_, other) => {
                    *capability = other;
                    Err(Failure::Refused)
                }
            }
        } else if badge & CONNECTION == 0 {
            match label {
                GIVE => self.give(badge, words[0], card).map(|words| (words, None)),
                _ => Err(Failure::Refused),
            }
        } else {
            let is_it = |p: &Program| p.state == State::Connected && p.badge == badge;
            match self.programs.iter().position(is_it) {
                Some(i) if label == HAND_OVER => self
                    .hand_over(i, words[0])
                    // It's for others.
                    .map(|picture| ([0; 4], Some((picture, rights::SEND | rights::GRANT)))),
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
        download: Option<u64>,
        card: &mut Card,
    ) -> Result<([u64; 4], Option<Sent>), Failure> {
        if let Some(badge) = download {
            let there = self.programs.iter().filter(|p| p.state != State::Free);
            let all = there.clone().filter(|p| p.download.is_some()).count();
            let same = there.filter(|p| p.download == Some(badge)).count();
            if same >= MOST_EACH || all >= MOST_FOR_DOWNLOADS {
                delete(notification.0)?;
                return Err(Failure::Refused);
            }
        }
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
        program.ticket = None;
        program.download = download;
        program.on_card = 0;
        let slot = card.start_context(context(i));
        card.notify();
        self.add_work(slot, i, Range::default(), None);
        let words = [kind.set, kind.version, kind.size, 0].map(u64::from);
        Ok((words, Some((connection, rights::SEND))))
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
            SHARE | TAKE_BACK | IS_DONE | LEAVE | EXPECT => 0,
            MAKE => Card::RESOURCE_SLOTS + 1,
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
            EXPECT => {
                let ticket = new_ticket()?;
                self.programs[i].ticket = Some(ticket);
                one(ticket)
            }
            FORGET if self.is_lent_to(Taker::Program(i), words[0]) => {
                one(self.give_back(i, words[0], card))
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
            let failure = match resource.state {
                Stage::Free | Stage::Lent => continue,
                Stage::Used => Failure::Refused,
                Stage::Going => Failure::Busy,
            };
            if resource.range.overlaps(range) {
                return Err(failure);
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
        let download = self.programs[i].download;
        // A program can have more connections, but not more memory.
        let same = self.programs.iter().filter(|p| p.download == download);
        let used: u64 = same.map(|p| p.on_card).sum();
        let program = &mut self.programs[i];
        let mut places = 0..MOST_RESOURCES;
        let place = places.find(|i| program.resources.get(*i).state == Stage::Free);
        let place = place.ok_or(Failure::Refused)?;
        let number = number_of(i, place);
        let mut cleaning = None;
        let mut on_card = 0;
        if download.is_some() {
            let memory = u64::from(range.count) * FRAME_SIZE;
            let new = Cleaning::new(of_core(shape), number, memory).ok_or(Failure::Refused)?;
            on_card = new.bytes.div_ceil(FRAME_SIZE);
            if (used + on_card) * FRAME_SIZE > MOST_BYTES {
                return Err(Failure::Refused);
            }
            cleaning = Some(new);
        }
        let resource = Resource {
            state: Stage::Used,
            on_card: on_card as u32,
            range,
            handed_over: 0,
        };
        let supply = self.supply.as_ref().expect("set up before");
        program.resources.set(place, resource, supply)?;
        program.on_card += on_card;
        program.places = program.places.max(place + 1);
        let slots = card.start_resource(context(i), number, shape, &self.pieces);
        // Before the program knows the number, so none of its commands can come first.
        let commands = cleaning.as_ref().map(Cleaning::words);
        let commands = commands.filter(|commands| !commands.is_empty());
        let cleaned = commands.map(|commands| card.start_cleaning(context(i), commands));
        card.notify();
        for slot in slots.into_iter().flatten().chain(cleaned) {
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

fn of_core(shape: Shape) -> gpu_core::Shape {
    gpu_core::Shape {
        target: shape.target,
        format: shape.format,
        bind: shape.bind,
        width: shape.width,
        height: shape.height.into(),
        depth: shape.depth.into(),
        layers: shape.layers.into(),
        last_level: shape.last_level.into(),
        samples: shape.samples.into(),
    }
}

/// Nobody can guess it, so whoever knows it got it from the one that asked.
fn new_ticket() -> Result<u64, Failure> {
    let mut bytes = [0; 8];
    random::fill(&mut bytes).map_err(|_| Failure::Refused)?;
    Ok(u64::from_le_bytes(bytes))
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
