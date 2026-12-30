//! Sockets that other programs connect to, for compositors. The other end uses
//! [`rt::compositor`], and never sees a socket.
//!
//! There are only two of the usual names for them: nobody can listen unless the
//! program called [`allow`] with an endpoint that it was given, and then what `bind`
//! says makes no difference.
//!
//! What a program shares for a `wl_shm` pool comes with its next requests, as a
//! number of shared memory. What C code sends the other way, such as a keymap, waits
//! here until the program asks for a copy.

use crate::{
    Local, bus,
    compositor::{self, Client},
    descriptors::{Open, What, add, add_new, fail, get},
    events::{ERROR, HANG_UP, IN, OUT},
    files::Failure,
    gpu::Picture,
    heap, internet,
    lock::hold,
    news,
    posix::{EINVAL, set_errno},
    pty,
    shared::Memory,
    sockets::{Queue, Socket},
    streams::{Moved, PART, Served},
    threads,
};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use alloc::{
    collections::VecDeque,
    rc::{Rc, Weak},
    vec::Vec,
};
use core::{
    cell::{Cell, OnceCell, RefCell},
    ffi::c_void,
    num::NonZeroU32,
    sync::atomic::{AtomicBool, Ordering},
};
use rt::{
    Extra, Message, Notification, Received, clock,
    compositor::{
        CLOSE, CONNECT, FRAME, IN_USE, INPUT, OK, PICTURE, POOL, READ, RECEIVE, REFUSED,
        RING_FRAMES, Receiver, STREAM, Sender, WAKE, WRITE, compositor_side, memories_sent,
    },
    loader::add_tables,
    object::{copy, delete, make, map, unmap},
    reply_with,
    service::{self, CALLS},
    sleep,
};
use wayland::wire::{HEADER, Header, MAX_MESSAGE};

/// How many programs can be connected at once. The addresses from [`START`] have room for 64,
/// with the one of [`EXPECTED`].
const MAX_PROGRAMS: usize = 48;
/// How much memory each can share at most, in frames. That's enough for 14 buffers of 3440 by
/// 1340 pixels. A desktop needs two or three for each large window and for what's behind them,
/// and it ends if there's no room. The pool only counts it as this program's own, so there has
/// to be some limit.
const SHARED_FRAMES: u64 = 1 << 16;
/// The place of the one that [`expect`] is about, after the others.
const EXPECTED: usize = MAX_PROGRAMS;
/// How much C code can send that the program didn't take yet. Programs in Rust never do.
const MOST_SENT: usize = 16;
/// How many pools and streams a program can name before it sends requests for them.
const MOST_NAMED: usize = 32;

/// Nothing else in a program uses addresses from here on, up to the end of the last
/// program's memory.
const START: u64 = 0x78_0000_0000;

/// Marks the badge of a connection. Init's badges are small numbers.
const CONNECTION: u64 = 1 << 63;

/// How often it looks for programs that are gone, in milliseconds.
const CHECK_EVERY: u64 = 500;
/// How soon it tries again to send what had no room.
const RETRY_AFTER: u64 = 20;
/// A program that is always busy still has to listen this often.
const LISTEN_EVERY: u64 = 10;
/// Nobody can have more requests waiting, in bytes.
const MOST_WAITING: usize = 64 << 10;

/// Memory for one program.
#[derive(Default)]
struct Slot {
    /// The last piece of memory from the pool. The slot's number is the mark for all of them.
    region: Option<u64>,
    state: State,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum State {
    #[default]
    Free,
    Used,
    /// The program still has some of it mapped.
    Leaving,
}

static SLOTS: Local<Vec<Slot>> = Local::new(Vec::new());

/// What the pool calls the memory of a slot. The C library's own marks are much larger.
const fn mark(slot: usize) -> u64 {
    slot as u64 + 1
}

fn address(slot: usize, page: u64) -> u64 {
    START + (slot as u64 * SHARED_FRAMES + page) * FRAME_SIZE
}

/// Makes a frame for a program, from another piece of the pool if it needs one.
fn make_frame(slot: usize) -> Option<u64> {
    let pool = heap::pool()?;
    SLOTS.with(|slots| {
        let region = &mut slots[slot].region;
        if let Some(old) = *region {
            match make(old, kind::FRAME) {
                Err(Error::OutOfMemory) => {}
                result => return result.ok(),
            }
        }
        let new = pool.take(mark(slot)).ok()?;
        if let Some(old) = region.replace(new) {
            let _ = delete(old);
        }
        make(new, kind::FRAME).ok()
    })
}

/// The memory that a program shares. It stays until nothing here uses it, which can
/// be long after the connection is closed.
pub struct Area {
    slot: usize,
    frames: Cell<u64>,
    /// What C code got of it, and may still use.
    memories: RefCell<Vec<Weak<Memory>>>,
}

impl Area {
    fn address(&self, page: u64) -> u64 {
        address(self.slot, page)
    }

    /// Makes one more frame, and returns its handle.
    fn add_frame(&self) -> Option<u64> {
        let (space, memory) = heap::source();
        let page = self.frames.get();
        if page == SHARED_FRAMES {
            return None;
        }
        let address = self.address(page);
        let frame = make_frame(self.slot)?;
        // SAFETY: nothing uses this part of the memory yet. The program can always
        // write to it, so Rust code here never has references to it. C code expects
        // the same of memory from another program.
        let map = || unsafe { map(space, frame, address, access::READ_WRITE) };
        let result = match map() {
            Err(Error::NoPageTable) => add_tables(memory, space, address).and_then(|()| map()),
            result => result,
        };
        if result.is_err() {
            let _ = delete(frame);
            return None;
        }
        self.frames.set(page + 1);
        Some(frame)
    }
}

impl Area {
    /// Whether the program shares all of this. What it does with its own memory is up to
    /// it.
    pub fn has(&self, start: *mut u8, size: usize) -> bool {
        let first = (start as u64 - self.address(0)) / FRAME_SIZE;
        first + (size as u64).div_ceil(FRAME_SIZE) <= self.frames.get()
    }

    fn lend(&self, memory: &Rc<Memory>) {
        let mut all = self.memories.borrow_mut();
        all.retain(|memory| memory.strong_count() > 0);
        all.push(Rc::downgrade(memory));
    }

    /// Whether anything here still uses some of these frames.
    fn is_in_use(&self, first: u64, count: u64) -> bool {
        let (start, end) = (self.address(first), self.address(first + count));
        let all = self.memories.borrow();
        all.iter().filter_map(Weak::upgrade).any(|memory| {
            let own = memory.start() as u64;
            own < end && start < own + memory.size() as u64
        })
    }
}

impl Drop for Area {
    fn drop(&mut self) {
        let (space, _) = heap::source();
        for page in 0..self.frames.get() {
            // SAFETY: whatever used it also had the area.
            let _ = unsafe { unmap(space, self.address(page)) };
        }
        SLOTS.with(|slots| slots[self.slot].state = State::Leaving);
    }
}

/// Another program that is connected.
pub struct Connection {
    badge: u64,
    /// The badge that init gave the program. It's 0 while it's only [expected](expect).
    caller: Cell<u64>,
    /// There is none while it's only [expected](expect).
    notification: Cell<Option<Notification>>,
    /// There are none until the program has the first frames.
    rings: RefCell<Option<(Receiver, Sender)>>,
    area: OnceCell<Rc<Area>>,
    /// The first frame that nobody here has got yet, until the program names a pool.
    next_pool: Cell<Option<u64>>,
    /// What the program named for its next requests.
    named: RefCell<Vec<Named>>,
    /// What C code sent.
    sent: RefCell<VecDeque<Sent>>,
    streams: Served,
    incoming: RefCell<Queue>,
    /// Events that the ring had no room for.
    outgoing: RefCell<Vec<u32>>,
    is_gone: Cell<bool>,
}

enum Named {
    /// The first frame of a pool, and how many there are.
    Pool(u64, u64),
    /// What others write to, or a picture on the graphics card.
    Open(Rc<Open>),
}

enum Sent {
    Memory(Rc<Memory>),
    /// The number of a stream.
    Stream(u64),
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(notification) = self.notification.get() {
            let _ = delete(notification.0);
        }
    }
}

impl Connection {
    pub fn ready(&self) -> u32 {
        if self.is_gone.get() {
            return IN | OUT | HANG_UP | ERROR;
        }
        let has_bytes = !self.incoming.borrow().is_empty();
        let has_room = self.outgoing.borrow().is_empty();
        (if has_bytes { IN } else { 0 }) | (if has_room { OUT } else { 0 })
    }

    /// Takes over all requests, so that the program can go on.
    fn pull(&self) {
        let mut rings = self.rings.borrow_mut();
        let Some((requests, _)) = &mut *rings else {
            return;
        };
        let mut incoming = self.incoming.borrow_mut();
        let mut message = [0; MAX_MESSAGE];
        let mut bytes = Vec::new();
        while incoming.length() + bytes.len() < MOST_WAITING {
            match requests.receive(&mut message) {
                Ok(Some(words)) => bytes.extend(words.iter().flat_map(|w| w.to_le_bytes())),
                Ok(None) => break,
                Err(_) => {
                    self.is_gone.set(true);
                    break;
                }
            }
        }
        if bytes.is_empty() {
            return;
        }
        let mut with = Vec::new();
        let area = self.area.get().expect("the rings are in there");
        let mut named = core::mem::take(&mut *self.named.borrow_mut());
        let end = area.frames.get();
        if let Some(first) = self.next_pool.get().filter(|first| *first < end) {
            self.next_pool.set(Some(end));
            named.push(Named::Pool(first, end - first));
        }
        for this in named {
            let (first, count) = match this {
                Named::Pool(first, count) => (first, count),
                Named::Open(open) => {
                    with.push(open);
                    continue;
                }
            };
            let start = area.address(first) as *mut u8;
            let size = (count * FRAME_SIZE) as usize;
            let memory = Rc::new(Memory::of_program(start, size, area.clone()));
            area.lend(&memory);
            with.push(Rc::new(Open::new(What::Memory(memory), true, true)));
        }
        incoming.push(bytes, with);
    }

    pub fn receive(&self, to: &mut [&mut [u8]]) -> Result<(usize, Vec<Rc<Open>>), Failure> {
        if self.incoming.borrow().is_empty() {
            self.pull();
        }
        let mut incoming = self.incoming.borrow_mut();
        match (incoming.is_empty(), self.is_gone.get()) {
            (true, true) => Ok((0, Vec::new())),
            (true, false) => Err(Failure::TryAgain),
            _ => Ok(incoming.take(to)),
        }
    }

    /// Takes all of it, or nothing if there is still something from before.
    pub fn send(&self, from: &[&[u8]], with: &[Rc<Open>]) -> Result<usize, Failure> {
        self.push();
        if self.is_gone.get() {
            return Err(Failure::Disconnected);
        }
        if !self.outgoing.borrow().is_empty() {
            return Err(Failure::TryAgain);
        }
        let bytes = from.concat();
        let (words, rest) = bytes.as_chunks();
        if !rest.is_empty() {
            return Err(Failure::BadArgument);
        }
        for open in with {
            match &open.what {
                What::Memory(memory) => self.announce(|| Sent::Memory(memory.clone())),
                What::Picture(_) => return Err(Failure::NotSupported),
                _ if open.can_write => {
                    self.announce(|| Sent::Stream(self.streams.send(open.clone())));
                }
                _ => return Err(Failure::NotSupported),
            }
        }
        let words = words.iter().map(|word| u32::from_le_bytes(*word));
        self.outgoing.borrow_mut().extend(words);
        self.push();
        Ok(bytes.len())
    }

    /// The program sees the count before the message that this belongs to.
    fn announce(&self, what: impl FnOnce() -> Sent) {
        let mut sent = self.sent.borrow_mut();
        // Whoever takes nothing doesn't miss it either.
        if self.rings.borrow().is_none() || sent.len() == MOST_SENT {
            return;
        }
        sent.push_back(what());
        let area = self.area.get().expect("the rings are in there");
        // SAFETY: that's where the rings are, and they stay as long as the area.
        let count = unsafe { memories_sent(area.address(0)) };
        count.fetch_add(1, Ordering::Release);
    }

    /// Whether the program can say that these frames are for something.
    fn owns(&self, first: u64, count: u64) -> bool {
        let end = self.area.get().map_or(0, |area| area.frames.get());
        first >= RING_FRAMES && first.checked_add(count).is_some_and(|last| last <= end)
    }

    fn name_pool(&self, first: u64, count: u64) -> bool {
        let mut named = self.named.borrow_mut();
        if count == 0 || !self.owns(first, count) || named.len() == MOST_NAMED {
            return false;
        }
        self.next_pool.set(None);
        named.push(Named::Pool(first, count));
        true
    }

    /// Whether C code uses some of these frames, or will once it reads the requests. It's
    /// nothing if they aren't the program's.
    fn is_in_use(&self, first: u64, count: u64) -> Option<bool> {
        if !self.owns(first, count) {
            return None;
        }
        let named = self.named.borrow();
        let is_named = named.iter().any(|this| match this {
            Named::Pool(other, length) => *other < first + count && first < other + length,
            Named::Open(_) => false,
        });
        Some(is_named || self.area.get()?.is_in_use(first, count))
    }

    /// Makes a stream, and returns its number.
    fn name_stream(&self) -> Option<u64> {
        let mut named = self.named.borrow_mut();
        if named.len() == MOST_NAMED {
            return None;
        }
        self.next_pool.set(None);
        let (number, open) = self.streams.receive();
        named.push(Named::Open(open));
        Some(number)
    }

    /// Takes what the program drew on the graphics card. It stays from here on, even if the
    /// program is done with it before anyone reads the request.
    fn name_picture(&self, capability: u64) -> bool {
        // This lets go of the capability if it fails.
        let Ok(picture) = Picture::receive(capability) else {
            return false;
        };
        let mut named = self.named.borrow_mut();
        if named.len() == MOST_NAMED {
            return false;
        }
        self.next_pool.set(None);
        let open = Open::new(What::Picture(picture), true, false);
        named.push(Named::Open(Rc::new(open)));
        true
    }

    /// Where the frame is that a program wants to use for a stream.
    fn part(&self, frame: u64) -> Option<*mut u8> {
        let area = self.area.get().filter(|_| self.owns(frame, 1))?;
        Some(area.address(frame) as *mut u8)
    }

    fn read_stream(&self, number: u64, frame: u64) -> Option<Moved> {
        let part = self.part(frame)?;
        let mut bytes = [0; PART];
        let moved = self.streams.read(number, &mut bytes);
        // SAFETY: the frame is mapped as long as the area is there. The program can use
        // it at any time, so this copies without references.
        unsafe { part.copy_from_nonoverlapping(bytes.as_ptr(), moved.0 as usize) };
        Some(moved)
    }

    fn write_stream(&self, number: u64, frame: u64, length: u64) -> Option<Moved> {
        let part = self.part(frame)?;
        let mut bytes = [0; PART];
        let bytes = bytes.get_mut(..usize::try_from(length).ok()?)?;
        // SAFETY: as above.
        unsafe { part.copy_to_nonoverlapping(bytes.as_mut_ptr(), bytes.len()) };
        Some(self.streams.write(number, bytes))
    }

    /// Returns the size and the number of the stream, one of which is 0, of what C code
    /// sent first. If it's memory, this copies it to these frames if it fits.
    fn give(&self, first: u64, count: u64) -> Option<(u64, u64)> {
        let mut sent = self.sent.borrow_mut();
        self.next_pool.set(None);
        let memory = match sent.front()? {
            Sent::Memory(memory) => memory,
            Sent::Stream(number) => {
                let number = *number;
                sent.pop_front();
                return Some((0, number));
            }
        };
        let size = memory.size();
        if count * FRAME_SIZE < size as u64 {
            return Some((size as u64, 0));
        }
        let area = self.area.get().filter(|_| self.owns(first, count))?;
        memory.copy_to(area.address(first) as *mut u8);
        sent.pop_front();
        Some((size as u64, 0))
    }

    /// Moves as many whole messages as possible to the ring.
    fn push(&self) {
        let mut outgoing = self.outgoing.borrow_mut();
        let mut rings = self.rings.borrow_mut();
        let Some((_, events)) = &mut *rings else {
            return;
        };
        let mut done = 0;
        while let Some(header) = outgoing[done..].first_chunk::<HEADER>() {
            let Some(header) = Header::read(*header) else {
                // This program sent nonsense.
                self.is_gone.set(true);
                break;
            };
            let message = outgoing.get(done..done + header.length);
            if !message.is_some_and(|message| events.send(message)) {
                break;
            }
            done += header.length;
        }
        if done > 0 {
            outgoing.drain(..done);
            self.is_there();
        }
    }

    /// Wakes the program up. When its memory is freed, so is its notification, and
    /// using that is the only way to find out. A program that wakes up for nothing
    /// goes back to sleep.
    fn is_there(&self) {
        let notification = self.notification.get();
        if notification.is_some_and(|notification| notification.notify().is_err()) {
            self.is_gone.set(true);
        }
    }
}

struct Listening {
    endpoint: u64,
    /// The badge of the input driver.
    driver: u64,
    /// The badges that [`expect`] is about.
    expected: [u64; 2],
    /// What it said, and the end of a socket that shows it to C code.
    input: Rc<RefCell<Queue>>,
    input_end: Weak<Open>,
    all: Vec<Rc<Connection>>,
    /// Those that `accept` returns next.
    new: VecDeque<Rc<Connection>>,
    connections: u64,
    last_check: u64,
    last_call: u64,
}

static LISTENING: Local<Option<Listening>> = Local::new(None);

/// Lets C code listen. `endpoint` is this program's own, and `driver` the badge of
/// the input driver. `expected` are the badges of the programs that [`expect`] waits for,
/// one at a time. Those that aren't there are 0. The memory that programs share comes from the pool.
pub fn allow(endpoint: u64, driver: u64, expected: [u64; 2]) -> Result<(), Error> {
    heap::pool().ok_or(Error::OutOfMemory)?;
    SLOTS.with(|slots| slots.resize_with(EXPECTED + 1, Slot::default));
    let listening = Listening {
        endpoint,
        driver,
        expected,
        input: Rc::default(),
        input_end: Weak::new(),
        all: Vec::new(),
        new: VecDeque::new(),
        connections: 0,
        last_check: 0,
        last_call: 0,
    };
    LISTENING.with(|this| *this = Some(listening));
    Ok(())
}

impl Listening {
    fn find(&self, badge: u64) -> Option<&Rc<Connection>> {
        self.all
            .iter()
            .find(|c| c.badge == badge && !c.is_gone.get())
    }

    /// Adds a connection that no program has yet.
    fn add_connection(&mut self) -> Rc<Connection> {
        self.connections += 1;
        let connection = Rc::new(Connection {
            // Nobody else can use it, because it changes with each connection.
            badge: CONNECTION | self.connections,
            caller: Cell::new(0),
            notification: Cell::new(None),
            rings: RefCell::new(None),
            area: OnceCell::new(),
            next_pool: Cell::new(Some(RING_FRAMES)),
            named: RefCell::default(),
            sent: RefCell::default(),
            streams: Served::default(),
            incoming: RefCell::default(),
            outgoing: RefCell::default(),
            is_gone: Cell::new(false),
        });
        self.all.push(connection.clone());
        connection
    }

    /// Returns a handle for the new connection. `caller` is who asks.
    fn connect(&mut self, caller: u64, notification: u64) -> Result<Option<u64>, Error> {
        let is_expected = self.expected.contains(&caller);
        let waiting = |c: &&Rc<Connection>| c.notification.get().is_none() && !c.is_gone.get();
        let waiting = self.all.iter().find(waiting).cloned();
        let slot = SLOTS.with(|slots| {
            let mut free = (0..slots.len()).filter(|slot| slots[*slot].state == State::Free);
            let slot = free.find(|slot| (*slot == EXPECTED) == is_expected)?;
            if !is_expected || waiting.is_some() {
                slots[slot].state = State::Used;
                return Some(slot);
            }
            None
        });
        let Some(slot) = slot else {
            // It can try again when what is left of the last one is gone.
            delete(notification)?;
            return Ok(None);
        };
        let connection = match waiting {
            Some(connection) if is_expected => connection,
            _ => self.add_connection(),
        };
        connection.caller.set(caller);
        connection
            .notification
            .set(Some(Notification(notification)));
        let frames = Cell::new(0);
        let memories = RefCell::default();
        let area = Area {
            slot,
            frames,
            memories,
        };
        let area = connection.area.set(Rc::new(area));
        assert!(area.is_ok(), "it had no notification, so it's new");
        copy(
            self.endpoint,
            rights::SEND | rights::GRANT,
            connection.badge,
        )
        .map(Some)
    }

    fn add_frame(&mut self, badge: u64) -> Option<u64> {
        let connection = self.find(badge)?.clone();
        let area = connection.area.get()?.clone();
        let frame = area.add_frame()?;
        if area.frames.get() == RING_FRAMES {
            // SAFETY: the frames were just mapped, one after the other. They stay as
            // long as the connection has the area, and are used for nothing else,
            // since pools only get later ones.
            let rings = unsafe { compositor_side(area.address(0)) };
            *connection.rings.borrow_mut() = Some(rings);
            if area.slot != EXPECTED {
                self.new.push_back(connection);
            }
        }
        Some(frame)
    }

    fn answer(&mut self, request: &Received) -> Result<(), Error> {
        let badge = request.badge;
        let mut unused = request.capability;
        // A capability for the caller, and the rights to pass on.
        let mut send = None;
        let mut result = (0, 0);
        let [first, second, third, _] = request.message.words;
        let done = match request.message.label {
            CONNECT if badge & CONNECTION == 0 => match unused.take() {
                Some(notification) => {
                    let connection = self.connect(badge, notification)?;
                    send = connection.map(|connection| (connection, rights::SEND));
                    connection.is_some()
                }
                None => false,
            },
            FRAME => {
                let frame = self.add_frame(badge);
                send = frame.map(|frame| (frame, rights::READ | rights::WRITE));
                frame.is_some()
            }
            WAKE => match self.find(badge) {
                Some(connection) => {
                    connection.pull();
                    true
                }
                None => false,
            },
            POOL => self
                .find(badge)
                .is_some_and(|connection| connection.name_pool(first, second)),
            IN_USE => {
                let used = self.find(badge).and_then(|c| c.is_in_use(first, second));
                result.0 = used.unwrap_or(true).into();
                used.is_some()
            }
            RECEIVE => {
                let given = self.find(badge).and_then(|c| c.give(first, second));
                result = given.unwrap_or_default();
                given.is_some()
            }
            STREAM => {
                let number = self.find(badge).and_then(|c| c.name_stream());
                result.0 = number.unwrap_or(0);
                number.is_some()
            }
            PICTURE => match (self.find(badge), unused.take()) {
                (Some(connection), Some(capability)) => connection.name_picture(capability),
                (_, other) => {
                    unused = other;
                    false
                }
            },
            label @ (READ | WRITE) => {
                let moved = self.find(badge).and_then(|c| match label {
                    READ => c.read_stream(first, second),
                    _ => c.write_stream(first, second, third),
                });
                let (count, is_over) = moved.unwrap_or_default();
                result = (count, is_over.into());
                moved.is_some()
            }
            CLOSE => match self.find(badge) {
                Some(connection) => {
                    connection.streams.close(first);
                    true
                }
                None => false,
            },
            INPUT if badge == self.driver => {
                let words = request.message.words.iter();
                let bytes: Vec<u8> = words.flat_map(|word| word.to_le_bytes()).collect();
                let mut input = self.input.borrow_mut();
                // Without anyone who reads it, it would only pile up.
                if input.length() < MOST_WAITING && self.input_end.strong_count() > 0 {
                    input.push(bytes, Vec::new());
                }
                true
            }
            _ => false,
        };
        if let Some(handle) = unused {
            delete(handle)?;
        }
        let answer = Message {
            label: if done { OK } else { REFUSED },
            words: [result.0, result.1, 0, 0],
        };
        let extra = Extra {
            send,
            accept: false,
        };
        // The caller may be gone.
        let _ = reply_with(answer, extra);
        match send {
            Some((handle, _)) => delete(handle),
            None => Ok(()),
        }
    }

    /// Does what can be done without a call: sends what waits, and cleans up.
    fn tidy(&mut self, now: u64) {
        let checks = now >= self.last_check + CHECK_EVERY;
        if checks {
            self.last_check = now;
        }
        for connection in &self.all {
            if !connection.outgoing.borrow().is_empty() {
                connection.push();
            }
            if connection.streams.has_news() || checks {
                connection.is_there();
            }
        }
        // `accept` can still return it, or C code has it open.
        self.all.retain(|connection| {
            let is_starting = connection.notification.get().is_some()
                && connection.rings.borrow().is_none()
                && !connection.is_gone.get();
            is_starting || Rc::strong_count(connection) > 1
        });
        SLOTS.with(|slots| {
            let slots = slots.iter_mut().enumerate();
            for (number, slot) in slots.filter(|(_, slot)| slot.state == State::Leaving) {
                if let Some(region) = slot.region.take() {
                    let _ = delete(region);
                }
                // It fails while the program has some of it mapped.
                if heap::pool().is_some_and(|pool| pool.give_back(mark(number)).is_ok()) {
                    slot.state = State::Free;
                }
            }
        });
    }

    fn is_sending(&self) -> bool {
        let mut all = self.all.iter();
        all.any(|connection| !connection.outgoing.borrow().is_empty())
    }

    /// Waits for one call, and answers it.
    fn listen(&mut self, limit: u64) {
        let limit = NonZeroU32::new(limit.clamp(1, CHECK_EVERY) as u32);
        let result = CALLS.recv_for(true, limit.expect("it's at least 1"));
        self.last_call = clock();
        match result.and_then(|request| self.answer(&request)) {
            Ok(()) | Err(Error::TimedOut) => {}
            // Not this program's fault, and it still has the others.
            Err(_) => sleep(1),
        }
    }
}

/// Lets time pass until another program could have done something, at most this many
/// milliseconds.
pub fn wait_for_others(limit: Option<u64>) {
    let limit = limit.unwrap_or(CHECK_EVERY);
    let is_reachable = LISTENING.with(|listening| {
        let Some(this) = listening else { return false };
        // It can't wait for calls and for the network at once.
        let retry = if this.is_sending() || internet::is_used() {
            RETRY_AFTER
        } else {
            limit
        };
        this.tidy(clock());
        this.listen(limit.min(retry));
        this.tidy(clock());
        true
    });
    if !is_reachable {
        // So it can wait for everything else at once.
        let bits = pty::wait(compositor::tidy(Some(limit)).unwrap_or(limit));
        news::handle(bits);
    }
}

/// Whether [`listen_alone`] runs.
static IS_ALONE: AtomicBool = AtomicBool::new(false);

/// What the thread runs that answers calls in a program with more than one. The others wait for
/// changes in this program, and can't wait for calls at the same time.
pub extern "C" fn listen_alone(_: *mut c_void) -> *mut c_void {
    loop {
        let limit = LISTENING.with(|this| match this {
            Some(this) if this.is_sending() => RETRY_AFTER,
            _ => CHECK_EVERY,
        });
        let limit = NonZeroU32::new(limit as u32).expect("it's not zero");
        let result = CALLS.recv_for(true, limit);
        let _lock = hold();
        let has_news = LISTENING.with(|this| {
            let Some(this) = this else { return false };
            let has_news = match result {
                Ok(request) => {
                    let _ = this.answer(&request);
                    // A program asks for its memory page by page.
                    request.message.label != FRAME || !this.new.is_empty()
                }
                Err(Error::TimedOut) => true,
                Err(_) => {
                    sleep(1);
                    false
                }
            };
            if has_news {
                this.tidy(clock());
            }
            has_news
        });
        if has_news {
            threads::changed();
        }
    }
}

/// Whether [`listen_alone`] has to start now, because there will be more threads.
pub fn needs_thread() -> bool {
    LISTENING.with(|this| this.is_some()) && !IS_ALONE.load(Ordering::Relaxed)
}

/// Says that [`listen_alone`] has its thread.
pub fn has_thread() {
    IS_ALONE.store(true, Ordering::Relaxed);
}

/// Takes notice of what other programs did, without waiting much.
pub fn look_at_others() {
    pty::look();
    LISTENING.with(|listening| {
        if let Some(this) = listening {
            let now = clock();
            this.tidy(now);
            if !IS_ALONE.load(Ordering::Relaxed) && now >= this.last_call + LISTEN_EVERY {
                this.listen(1);
            }
        }
    });
}

/// Makes the socket for the program that [`allow`] was told to expect, before that
/// connects. It never comes from `accept`, so C code can tell that it's the one.
/// Returns -1 if there is no such program.
pub fn expect() -> i32 {
    LISTENING.with(|listening| match listening {
        Some(this) if this.expected != [0; 2] => add_new(What::Program(this.add_connection()), 0),
        _ => fail(Failure::NotPermitted),
    })
}

/// The badge from init of the program at the other end of a socket. Whoever listens can tell
/// from it what the program may do.
pub fn caller(socket: i32) -> Option<u64> {
    let _lock = hold();
    match &get(socket).ok()?.what {
        What::Program(connection) => Some(connection.caller.get()).filter(|badge| *badge != 0),
        _ => None,
    }
}

/// Whether someone waits for `accept`.
pub fn is_anyone_new() -> bool {
    LISTENING.with(|this| this.as_ref().is_some_and(|this| !this.new.is_empty()))
}

/// Makes a socket from which C code reads what [`INPUT`] calls say. Each is four
/// words of 64 bits, as [`rt::compositor`] describes. Returns -1 if this program
/// may not listen.
#[unsafe(no_mangle)]
extern "C" fn minux_open_input() -> i32 {
    let _lock = hold();
    LISTENING.with(|listening| {
        let Some(this) = listening else {
            return set_errno(EINVAL);
        };
        let socket = What::Socket(Socket::reading(this.input.clone()));
        let open = Rc::new(Open::new(socket, true, false));
        this.input_end = Rc::downgrade(&open);
        add(open).unwrap_or_else(fail)
    })
}

#[unsafe(no_mangle)]
extern "C" fn socket(family: i32, kind: i32, protocol: i32) -> i32 {
    let _lock = hold();
    const AF_UNIX: i32 = 1;
    if family == internet::AF_INET {
        return internet::socket(kind, protocol);
    }
    if family != AF_UNIX {
        return fail(Failure::WrongFamily);
    }
    if LISTENING.with(|this| this.is_some()) {
        add_new(What::Listener, kind)
    } else if compositor::is_granted() || bus::is_granted() {
        add_new(What::Client(Client::default()), kind)
    } else {
        fail(Failure::WrongFamily)
    }
}

/// Runs only for a socket that can listen.
fn with_listener(number: i32, f: impl FnOnce() -> i32) -> i32 {
    match get(number) {
        Ok(open) if matches!(open.what, What::Listener) => f(),
        Ok(_) => fail(Failure::NotSocket),
        Err(why) => fail(why),
    }
}

#[unsafe(no_mangle)]
extern "C" fn bind(socket: i32, _address: *const c_void, _length: u32) -> i32 {
    let _lock = hold();
    with_listener(socket, || 0)
}

/// From here on, other programs can count on this one.
#[unsafe(no_mangle)]
extern "C" fn listen(socket: i32, _waiting: i32) -> i32 {
    let _lock = hold();
    with_listener(socket, || match service::ready() {
        Ok(()) => 0,
        Err(_) => set_errno(EINVAL),
    })
}

/// Never waits. Nobody has a name, so the address stays as it is.
#[unsafe(no_mangle)]
extern "C" fn accept(socket: i32, _address: *mut c_void, _length: *mut u32) -> i32 {
    let _lock = hold();
    with_listener(socket, || {
        let new = LISTENING.with(|this| this.as_mut()?.new.pop_front());
        match new {
            Some(connection) => add_new(What::Program(connection), 0),
            None => fail(Failure::TryAgain),
        }
    })
}
