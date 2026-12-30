//! The program's end of a connection to a compositor, as a socket. libwayland finds
//! nothing unusual about it. See [`rt::compositor`] for what is behind it.
//!
//! There is one only after [`use_compositor`], and then `connect` leads there
//! whatever the address says.
//!
//! Pictures must be in memory that both can use. A file can't become that later, so as
//! long as there is a connection, all memory from `memfd_create` is shared with the
//! compositor from the start. Nothing else in the program is.

use crate::{
    Local, bus,
    descriptors::{Open, What},
    events::{ERROR, HANG_UP, IN, OUT, wait_until_ready},
    files::Failure,
    gpu::Picture,
    heap, news,
    shared::Memory,
    sockets::Queue,
    streams::Streams,
};
use abi::{Error, FRAME_SIZE, access, rights};
use alloc::{
    rc::{Rc, Weak},
    vec::Vec,
};
use core::{
    cell::{Cell, OnceCell, RefCell},
    sync::atomic::{AtomicU32, Ordering},
};
use rt::{
    Endpoint, Extra, Message, clock,
    compositor::{
        CONNECT, FRAME, IN_USE, OK, PICTURE, POOL, RECEIVE, RING_FRAMES, Receiver, STREAM, Sender,
        WAKE, memories_sent, program_side,
    },
    loader::add_tables,
    object::{copy, delete, map},
    sleep,
};
use wayland::wire::{HEADER, Header, MAX_MESSAGE};

/// Nothing else in a program uses addresses from here on, up to the end of the last
/// connection.
const START: u64 = 0x22_0000_0000;
/// How many frames each connection has addresses for.
const FRAMES: u64 = 1 << 18;
/// How many connections there can be, one after the other or at once.
const CONNECTIONS: u64 = 32;

/// How long to try when the compositor has no room, in milliseconds. It may still be
/// cleaning up after the program that was there before.
const TRY_FOR: u64 = 3000;
/// How soon it tries again to send what had no room.
const RETRY_AFTER: u64 = 20;
/// How often it looks whether the compositor is still there.
const CHECK_EVERY: u64 = 2000;
/// This much can wait here for the program, in bytes.
const MOST_WAITING: usize = 64 << 10;

static GRANT: Local<Option<Endpoint>> = Local::new(None);
static MADE: Local<u64> = Local::new(0);
/// Those that are open.
static ALL: Local<Vec<Weak<Link>>> = Local::new(Vec::new());

/// Lets C code connect to this compositor. Call this after [`crate::init`].
pub fn use_compositor(grant: Endpoint) {
    GRANT.with(|this| *this = Some(grant));
}

pub fn is_granted() -> bool {
    GRANT.with(|this| this.is_some())
}

/// The memory that both share. It stays until nothing here uses it.
pub struct Pages {
    endpoint: Endpoint,
    start: u64,
    /// How many frames there are so far.
    end: Cell<u64>,
    /// Which of them are free again, as the first and how many.
    free: RefCell<Vec<(u64, u64)>>,
    /// Those that this program is done with, but maybe not the compositor.
    left: RefCell<Vec<(u64, u64)>>,
}

impl Drop for Pages {
    fn drop(&mut self) {
        let (space, _) = heap::source();
        for page in 0..self.end.get() {
            // SAFETY: whatever used it also had this.
            let _ = unsafe { rt::object::unmap(space, self.start + page * FRAME_SIZE) };
        }
        // With the last copy of this, the compositor can tell that nobody is there.
        let _ = delete(self.endpoint.0);
    }
}

impl Pages {
    fn add_frame(&self) -> Result<(), Error> {
        let page = self.end.get();
        if page == FRAMES {
            return Err(Error::OutOfMemory);
        }
        let request = Message {
            label: FRAME,
            ..Message::default()
        };
        let extra = Extra {
            send: None,
            accept: true,
        };
        let answer = self.endpoint.call_with(request, extra)?;
        let frame = answer.capability.ok_or(Error::OutOfMemory)?;
        let (space, memory) = heap::source();
        let address = self.start + page * FRAME_SIZE;
        // SAFETY: nothing uses this address yet. The compositor can write to it at any
        // time, so Rust code here never has references to it. C code expects that of
        // shared memory.
        let map = || unsafe { map(space, frame, address, access::READ_WRITE) };
        let result = match map() {
            Err(Error::NoPageTable) => add_tables(memory, space, address).and_then(|()| map()),
            result => result,
        };
        delete(frame)?;
        result?;
        self.end.set(page + 1);
        Ok(())
    }

    /// Returns that many zeroed pages in a row.
    pub fn allocate(&self, length: usize) -> Option<*mut u8> {
        let count = (length as u64).div_ceil(FRAME_SIZE);
        let found = self.take(count).or_else(|| {
            self.collect();
            self.take(count)
        });
        let first = match found {
            Some(first) => first,
            None => self.add_frames(count)?,
        };
        Some(self.clear(first, count))
    }

    /// Finds that many free ones in a row.
    fn take(&self, count: u64) -> Option<u64> {
        let mut free = self.free.borrow_mut();
        let range = free.iter_mut().find(|(_, length)| *length >= count)?;
        let first = range.0;
        *range = (range.0 + count, range.1 - count);
        Some(first)
    }

    /// Frees what the compositor is done with by now.
    fn collect(&self) {
        let left = self.left.take();
        for (first, count) in left {
            if self.is_in_use(first, count) {
                self.left.borrow_mut().push((first, count));
            } else {
                self.release(first, count);
            }
        }
    }

    fn is_in_use(&self, first: u64, count: u64) -> bool {
        let request = Message {
            label: IN_USE,
            words: [first, count, 0, 0],
        };
        // A compositor that doesn't know this refuses.
        let answer = self.endpoint.call(request);
        answer.is_ok_and(|answer| answer.label == OK && answer.words[0] != 0)
    }

    /// Makes that many frames in a row, and returns the first.
    fn add_frames(&self, count: u64) -> Option<u64> {
        let first = self.end.get();
        while self.end.get() < first + count {
            if self.add_frame().is_err() {
                self.release(first, self.end.get() - first);
                return None;
            }
        }
        Some(first)
    }

    /// The caller has just got these pages.
    fn clear(&self, first: u64, count: u64) -> *mut u8 {
        let start = (self.start + first * FRAME_SIZE) as *mut u8;
        // SAFETY: it's mapped, and nothing uses it any more.
        unsafe { start.write_bytes(0, (count * FRAME_SIZE) as usize) };
        start
    }

    /// Adds zeroed pages at the end of what [`Self::allocate`] returned, if nothing else
    /// is there.
    pub fn extend(&self, start: *mut u8, old: usize, new: usize) -> bool {
        self.collect();
        let next = self.page(start) + (old as u64).div_ceil(FRAME_SIZE);
        let count = self.page(start) + (new as u64).div_ceil(FRAME_SIZE) - next;
        let is_free = {
            let mut free = self.free.borrow_mut();
            let range = free.iter_mut().find(|range| range.0 == next);
            range.is_some_and(|range| {
                let is_enough = range.1 >= count;
                if is_enough {
                    *range = (range.0 + count, range.1 - count);
                }
                is_enough
            })
        };
        if !is_free && (next != self.end.get() || self.add_frames(count).is_none()) {
            return false;
        }
        self.clear(next, count);
        true
    }

    /// Nobody uses these any more.
    fn release(&self, mut first: u64, mut count: u64) {
        let mut free = self.free.borrow_mut();
        free.retain(|&(other, length)| {
            if other + length == first {
                first = other;
            } else if other != first + count {
                return length > 0;
            }
            count += length;
            false
        });
        free.push((first, count));
    }

    /// The opposite of [`Self::allocate`]. The compositor may still show what is there.
    pub fn give_back(&self, start: *mut u8, length: usize) {
        let range = (self.page(start), (length as u64).div_ceil(FRAME_SIZE));
        self.left.borrow_mut().push(range);
    }

    pub fn page(&self, start: *mut u8) -> u64 {
        (start as u64 - self.start) / FRAME_SIZE
    }
}

/// Where new shared memory comes from, if there is a connection.
pub fn pages() -> Option<Rc<Pages>> {
    let all = ALL.with(|all| all.iter().rev().find_map(Weak::upgrade));
    all.map(|link| link.pages.clone())
}

/// A connection.
struct Link {
    pages: Rc<Pages>,
    rings: RefCell<(Sender, Receiver)>,
    /// How often the compositor sent memory, and how often this program took it.
    sent: &'static AtomicU32,
    taken: Cell<u32>,
    incoming: RefCell<Queue>,
    /// Requests that the ring had no room for.
    outgoing: RefCell<Vec<u32>>,
    streams: Streams,
    next_check: Cell<u64>,
    is_gone: Cell<bool>,
}

fn try_to_connect(grant: Endpoint) -> Result<Option<Endpoint>, Error> {
    let news = copy(
        news::notification()?.0,
        rights::SEND | rights::GRANT,
        news::COMPOSITOR,
    )?;
    let request = Message {
        label: CONNECT,
        ..Message::default()
    };
    let extra = Extra {
        send: Some((news, rights::SEND | rights::GRANT)),
        accept: true,
    };
    let answer = grant.call_with(request, extra);
    delete(news)?;
    let answer = answer?;
    Ok(answer.capability.map(Endpoint))
}

impl Link {
    fn new() -> Result<Rc<Self>, Failure> {
        let grant = GRANT.with(|this| *this).ok_or(Failure::NotAllowed)?;
        let number = MADE.with(|made| {
            *made += 1;
            *made - 1
        });
        if number >= CONNECTIONS {
            return Err(Failure::NoMemory);
        }
        let end = clock() + TRY_FOR;
        let endpoint = loop {
            match try_to_connect(grant) {
                Ok(Some(endpoint)) => break endpoint,
                Ok(None) if clock() < end => sleep(RETRY_AFTER),
                Ok(None) | Err(_) => return Err(Failure::Refused),
            }
        };
        let pages = Pages {
            endpoint,
            start: START + number * FRAMES * FRAME_SIZE,
            end: Cell::new(0),
            free: RefCell::default(),
            left: RefCell::default(),
        };
        for _ in 0..RING_FRAMES {
            pages.add_frame().map_err(|_| Failure::NoMemory)?;
        }
        // SAFETY: the frames were just mapped, and stay as long as the pages, which this
        // keeps. Nothing else gets them, since they are never free.
        let (rings, sent) = unsafe { (program_side(pages.start), memories_sent(pages.start)) };
        let link = Rc::new(Self {
            pages: Rc::new(pages),
            rings: RefCell::new(rings),
            sent,
            taken: Cell::new(0),
            incoming: RefCell::default(),
            outgoing: RefCell::default(),
            streams: Streams::default(),
            next_check: Cell::new(0),
            is_gone: Cell::new(false),
        });
        ALL.with(|all| {
            all.retain(|link| link.strong_count() > 0);
            all.push(Rc::downgrade(&link));
        });
        Ok(link)
    }

    fn call(&self, label: u64, words: [u64; 3]) -> Result<[u64; 2], Failure> {
        let request = Message {
            label,
            words: [words[0], words[1], words[2], 0],
        };
        match self.pages.endpoint.call(request) {
            Ok(answer) if answer.label == OK => Ok([answer.words[0], answer.words[1]]),
            // The compositor never refuses what it can do.
            _ => {
                self.is_gone.set(true);
                Err(Failure::Disconnected)
            }
        }
    }

    /// The compositor refuses if it doesn't use the graphics card.
    fn send_picture(&self, picture: &Picture) -> Result<(), Failure> {
        let request = Message {
            label: PICTURE,
            ..Message::default()
        };
        let extra = Extra {
            // Not for passing on.
            send: Some((picture.capability(), rights::SEND)),
            accept: false,
        };
        match self.pages.endpoint.call_with(request, extra) {
            Ok(answer) if answer.message.label == OK => Ok(()),
            _ => Err(Failure::NotSupported),
        }
    }

    /// Gets what the compositor sent: a copy of memory that belongs to this program, or
    /// a stream to write to.
    fn take(&self) -> Result<Rc<Open>, Failure> {
        let [size, number] = self.call(RECEIVE, [0; 3])?;
        let size = size as usize;
        if size == 0 {
            return Ok(self.streams.writer(number));
        }
        let start = self.pages.allocate(size).ok_or(Failure::NoMemory)?;
        let first = self.pages.page(start);
        self.call(RECEIVE, [first, (size as u64).div_ceil(FRAME_SIZE), 0])?;
        let memory = Memory::shared(start, size, self.pages.clone());
        Ok(Rc::new(Open::new(
            What::Memory(Rc::new(memory)),
            true,
            true,
        )))
    }

    /// Takes over all events, so that the compositor has room for more.
    fn pull(&self) {
        let mut incoming = self.incoming.borrow_mut();
        let (_, events) = &mut *self.rings.borrow_mut();
        let mut message = [0; MAX_MESSAGE];
        let mut bytes = Vec::new();
        while incoming.length() + bytes.len() < MOST_WAITING {
            match events.receive(&mut message) {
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
        // The compositor counted it before it sent the event, so this sees it in time.
        let mut with = Vec::new();
        while self.taken.get() != self.sent.load(Ordering::Acquire) && !self.is_gone.get() {
            match self.take() {
                Ok(open) => {
                    self.taken.update(|taken| taken.wrapping_add(1));
                    with.push(open);
                }
                // Without it, the event makes no sense.
                Err(_) => self.is_gone.set(true),
            }
        }
        incoming.push(bytes, with);
    }

    /// Sends as many whole requests as possible.
    fn push(&self) {
        let mut outgoing = self.outgoing.borrow_mut();
        while !outgoing.is_empty() && !self.is_gone.get() {
            let mut done = 0;
            while let Some(header) = outgoing[done..].first_chunk::<HEADER>() {
                let Some(header) = Header::read(*header) else {
                    // This program sent nonsense.
                    self.is_gone.set(true);
                    break;
                };
                let message = outgoing.get(done..done + header.length);
                let (requests, _) = &mut *self.rings.borrow_mut();
                if !message.is_some_and(|message| requests.send(message)) {
                    break;
                }
                done += header.length;
            }
            outgoing.drain(..done);
            // Even if nothing fit, the compositor may make room now.
            if self.call(WAKE, [0; 3]).is_err() || done == 0 {
                break;
            }
        }
    }

    fn ready(&self) -> u32 {
        self.pull();
        if !self.outgoing.borrow().is_empty() {
            self.push();
        }
        if self.is_gone.get() {
            return IN | OUT | HANG_UP | ERROR;
        }
        let has_bytes = !self.incoming.borrow().is_empty();
        let has_room = self.outgoing.borrow().is_empty();
        (if has_bytes { IN } else { 0 }) | (if has_room { OUT } else { 0 })
    }

    fn receive(&self, to: &mut [&mut [u8]]) -> Result<(usize, Vec<Rc<Open>>), Failure> {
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
    fn send(&self, from: &[&[u8]], with: &[Rc<Open>]) -> Result<usize, Failure> {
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
            let memory = match &open.what {
                What::Memory(memory) => memory,
                What::Picture(picture) => {
                    self.send_picture(picture)?;
                    continue;
                }
                _ if open.can_write => {
                    let [number, _] = self.call(STREAM, [0; 3])?;
                    self.streams.read_to(number, open.clone());
                    continue;
                }
                _ => return Err(Failure::NotSupported),
            };
            let start = memory.start_in(&self.pages).ok_or(Failure::NotSupported)?;
            let count = (memory.size() as u64).div_ceil(FRAME_SIZE);
            self.call(POOL, [self.pages.page(start), count, 0])?;
        }
        let words = words.iter().map(|word| u32::from_le_bytes(*word));
        self.outgoing.borrow_mut().extend(words);
        self.push();
        Ok(bytes.len())
    }

    /// Finds out whether the compositor is still there, now and then.
    fn check(&self, now: u64) {
        if now >= self.next_check.get() {
            self.next_check.set(now + CHECK_EVERY);
            let _ = self.call(WAKE, [0; 3]);
        }
    }
}

/// A socket. It leads nowhere before `connect`.
#[derive(Default)]
pub struct Client(OnceCell<Leads>);

enum Leads {
    ToCompositor(Rc<Link>),
    ToBus(bus::Link),
}

impl Client {
    pub fn connect(&self, path: &[u8]) -> Result<(), Failure> {
        if self.0.get().is_some() {
            return Err(Failure::Connected);
        }
        let _ = self.0.set(match path {
            bus::PATH => Leads::ToBus(bus::Link::new()?),
            // There is only one, so the path makes no difference.
            _ => Leads::ToCompositor(Link::new()?),
        });
        Ok(())
    }

    pub fn ready(&self) -> u32 {
        match self.0.get() {
            None => OUT | HANG_UP,
            Some(Leads::ToCompositor(link)) => link.ready(),
            Some(Leads::ToBus(link)) => link.ready(),
        }
    }

    pub fn receive(
        &self,
        open: &Open,
        to: &mut [&mut [u8]],
        is_impatient: bool,
    ) -> Result<(usize, Vec<Rc<Open>>), Failure> {
        let mut receive = || match self.0.get().ok_or(Failure::NotConnected)? {
            Leads::ToCompositor(link) => link.receive(to),
            Leads::ToBus(link) => link.receive(to).map(|count| (count, Vec::new())),
        };
        match receive() {
            Err(Failure::TryAgain) if !is_impatient => {
                wait_until_ready(open, IN)?;
                receive()
            }
            result => result,
        }
    }

    pub fn send(
        &self,
        open: &Open,
        from: &[&[u8]],
        with: &[Rc<Open>],
        is_impatient: bool,
    ) -> Result<usize, Failure> {
        let link = match self.0.get().ok_or(Failure::NotConnected)? {
            Leads::ToCompositor(link) => link,
            Leads::ToBus(_) if !with.is_empty() => return Err(Failure::NotSupported),
            Leads::ToBus(link) => return link.send(from),
        };
        match link.send(from, with) {
            Err(Failure::TryAgain) if !is_impatient => {
                wait_until_ready(open, OUT)?;
                link.send(from, with)
            }
            result => result,
        }
    }
}

/// Looks after the connections, and returns how long it's fine to wait, in
/// milliseconds. It's 0 if something changed that the program may wait for.
pub fn tidy(limit: Option<u64>) -> Option<u64> {
    let all: Vec<_> = ALL.with(|all| all.iter().filter_map(Weak::upgrade).collect());
    let now = clock();
    let limits = all.iter().map(|link| {
        link.check(now);
        if link
            .streams
            .pump(&link.pages, &|label, words| link.call(label, words))
        {
            return 0;
        }
        match link.outgoing.borrow().is_empty() && !link.streams.is_stuck() {
            true => CHECK_EVERY,
            false => RETRY_AFTER,
        }
    });
    limits.chain(limit).min()
}
