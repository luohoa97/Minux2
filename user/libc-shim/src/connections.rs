//! Sockets that other programs connect to, for compositors. The other end uses
//! [`rt::compositor`], and never sees a socket.
//!
//! There are only two of the usual names for them: nobody can listen unless the
//! program called [`allow`] with an endpoint that it was given, and then what `bind`
//! says makes no difference.
//!
//! What a program shares for a `wl_shm` pool comes with its next requests, as a
//! number of shared memory. The other way, memory can't be sent yet. That's only for
//! keymaps, which Minux's own programs don't need.

use crate::{
    Local,
    descriptors::{Open, What, add, add_new, fail, get},
    events::{ERROR, HANG_UP, IN, OUT},
    files::Failure,
    heap, internet,
    lock::hold,
    news,
    posix::{EINVAL, set_errno},
    shared::Memory,
    sockets::{Queue, Socket},
};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use alloc::{
    collections::VecDeque,
    rc::{Rc, Weak},
    vec::Vec,
};
use core::{
    cell::{Cell, RefCell},
    ffi::c_void,
    num::NonZeroU32,
};
use rt::{
    Extra, Message, Notification, Received, clock,
    compositor::{
        CONNECT, FRAME, INPUT, OK, REFUSED, RING_FRAMES, Receiver, Sender, WAKE, compositor_side,
    },
    loader::add_tables,
    object::{copy, delete, make, make_region, map, reset, unmap},
    reply_with,
    service::{self, CALLS},
    sleep,
};
use wayland::wire::{HEADER, Header, MAX_MESSAGE};

/// How many programs can be connected at once.
const MAX_PROGRAMS: usize = 8;
/// How much memory each can share, in frames. That's enough for two buffers of 800 by
/// 600 pixels.
const SHARED_FRAMES: u64 = 1024;
/// How much untyped memory [`allow`] takes, in frames, with some for page tables.
pub const MEMORY: u64 = MAX_PROGRAMS as u64 * (SHARED_FRAMES + 1) + 32;

/// Nothing else in a program uses addresses from here on, up to the end of the last
/// program's memory.
const START: u64 = 0x21_0000_0000;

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
struct Slot {
    region: u64,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Used,
    /// The program still has some of it mapped.
    Leaving,
}

static SLOTS: Local<Vec<Slot>> = Local::new(Vec::new());

/// The memory that a program shares. It stays until nothing here uses it, which can
/// be long after the connection is closed.
pub struct Area {
    slot: usize,
    frames: Cell<u64>,
}

impl Area {
    fn address(&self, page: u64) -> u64 {
        START + (self.slot as u64 * SHARED_FRAMES + page) * FRAME_SIZE
    }

    /// Makes one more frame, and returns its handle.
    fn add_frame(&self) -> Option<u64> {
        let (space, _) = heap::source();
        let page = self.frames.get();
        if page == SHARED_FRAMES {
            return None;
        }
        let region = SLOTS.with(|slots| slots[self.slot].region);
        let frame = make(region, kind::FRAME).ok()?;
        // SAFETY: nothing uses this part of the memory yet. The program can always
        // write to it, so Rust code here never has references to it. C code expects
        // the same of memory from another program.
        if unsafe { map(space, frame, self.address(page), access::READ_WRITE) }.is_err() {
            let _ = delete(frame);
            return None;
        }
        self.frames.set(page + 1);
        Some(frame)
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
    notification: Notification,
    /// There are none until the program has the first frames.
    rings: RefCell<Option<(Receiver, Sender)>>,
    area: Rc<Area>,
    /// The first frame that nobody here has got yet.
    next_pool: Cell<u64>,
    incoming: RefCell<Queue>,
    /// Events that the ring had no room for.
    outgoing: RefCell<Vec<u32>>,
    is_gone: Cell<bool>,
}

impl Drop for Connection {
    fn drop(&mut self) {
        let _ = delete(self.notification.0);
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
        let (first, end) = (self.next_pool.get(), self.area.frames.get());
        if first < end {
            self.next_pool.set(end);
            let start = self.area.address(first) as *mut u8;
            let size = ((end - first) * FRAME_SIZE) as usize;
            let memory = Memory::of_program(start, size, self.area.clone());
            with.push(Rc::new(Open::new(
                What::Memory(Rc::new(memory)),
                true,
                true,
            )));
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
    pub fn send(&self, from: &[&[u8]]) -> Result<usize, Failure> {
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
        let words = words.iter().map(|word| u32::from_le_bytes(*word));
        self.outgoing.borrow_mut().extend(words);
        self.push();
        Ok(bytes.len())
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
        if self.notification.notify().is_err() {
            self.is_gone.set(true);
        }
    }
}

struct Listening {
    endpoint: u64,
    /// The badge of the input driver.
    driver: u64,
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
/// the input driver. Takes [`MEMORY`] from the C library's memory.
pub fn allow(endpoint: u64, driver: u64) -> Result<(), Error> {
    let (space, memory) = heap::source();
    let mut slots = Vec::new();
    for slot in 0..MAX_PROGRAMS as u64 {
        slots.push(Slot {
            region: make_region(memory, SHARED_FRAMES + 1)?,
            state: State::Free,
        });
        // The page tables stay when the frames go. Each covers 512 pages.
        for page in (0..SHARED_FRAMES).step_by(512) {
            let address = START + (slot * SHARED_FRAMES + page) * FRAME_SIZE;
            add_tables(memory, space, address)?;
        }
    }
    SLOTS.with(|all| *all = slots);
    let listening = Listening {
        endpoint,
        driver,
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

    /// Returns a handle for the new connection.
    fn connect(&mut self, notification: u64) -> Result<Option<u64>, Error> {
        let slot = SLOTS.with(|slots| {
            let slot = slots.iter().position(|slot| slot.state == State::Free)?;
            slots[slot].state = State::Used;
            Some(slot)
        });
        let Some(slot) = slot else {
            delete(notification)?;
            return Ok(None);
        };
        self.connections += 1;
        // Nobody else can use it, because it changes with each connection.
        let badge = CONNECTION | self.connections;
        self.all.push(Rc::new(Connection {
            badge,
            notification: Notification(notification),
            rings: RefCell::new(None),
            area: Rc::new(Area {
                slot,
                frames: Cell::new(0),
            }),
            next_pool: Cell::new(RING_FRAMES),
            incoming: RefCell::default(),
            outgoing: RefCell::default(),
            is_gone: Cell::new(false),
        }));
        copy(self.endpoint, rights::SEND | rights::GRANT, badge).map(Some)
    }

    fn add_frame(&mut self, badge: u64) -> Option<u64> {
        let connection = self.find(badge)?.clone();
        let frame = connection.area.add_frame()?;
        if connection.area.frames.get() == RING_FRAMES {
            // SAFETY: the frames were just mapped, one after the other. They stay as
            // long as the connection has the area, and are used for nothing else,
            // since pools only get later ones.
            let rings = unsafe { compositor_side(connection.area.address(0)) };
            *connection.rings.borrow_mut() = Some(rings);
            self.new.push_back(connection);
        }
        Some(frame)
    }

    fn answer(&mut self, request: &Received) -> Result<(), Error> {
        let badge = request.badge;
        let mut unused = request.capability;
        // A capability for the caller, and the rights to pass on.
        let mut send = None;
        let done = match request.message.label {
            CONNECT if badge & CONNECTION == 0 => match unused.take() {
                Some(notification) => {
                    let connection = self.connect(notification)?;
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
            ..Message::default()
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
            if checks {
                connection.is_there();
            }
        }
        // `accept` can still return it, or C code has it open.
        self.all.retain(|connection| {
            let is_starting = connection.rings.borrow().is_none() && !connection.is_gone.get();
            is_starting || Rc::strong_count(connection) > 1
        });
        SLOTS.with(|slots| {
            for slot in slots.iter_mut().filter(|slot| slot.state == State::Leaving) {
                // It fails while the program has it mapped.
                if reset(slot.region).is_ok() {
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
    LISTENING.with(|listening| match listening {
        // Nobody can reach this program, so it can wait for everything else at once.
        None => news::wait(limit),
        Some(this) => {
            // It can't wait for calls and for the network at once.
            let retry = if this.is_sending() || internet::is_used() {
                RETRY_AFTER
            } else {
                limit
            };
            this.listen(limit.min(retry));
            this.tidy(clock());
        }
    });
}

/// Takes notice of what other programs did, without waiting much.
pub fn look_at_others() {
    LISTENING.with(|listening| {
        if let Some(this) = listening {
            let now = clock();
            this.tidy(now);
            if now >= this.last_call + LISTEN_EVERY {
                this.listen(1);
            }
        }
    });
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
    if family != AF_UNIX || LISTENING.with(|this| this.is_none()) {
        return fail(Failure::WrongFamily);
    }
    add_new(What::Listener, 0)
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
