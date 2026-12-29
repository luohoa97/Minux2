//! The programs that are connected, and the memory shared with them.
//!
//! All of it is Easton's, so a program that ends leaves nothing behind that
//! would keep its own memory from being freed.

use crate::{ENDPOINT, MEMORY, SPACE};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use easton_core::server::{Host, MAX_CLIENTS, Server};
use rt::{
    Notification,
    compositor::{RING_FRAMES, Receiver, Sender, compositor_side},
    loader::add_tables,
    object::{copy, delete, make, make_region, map, reset, unmap},
    screen::{Flipper, Pixels},
};
use wayland::wire::MAX_MESSAGE;

/// How much memory each program can share, in frames. That's enough for two
/// buffers of 800 by 600 pixels.
const SHARED_FRAMES: u64 = 1024;

/// Nothing else in this program uses addresses from here on. Each program has
/// the same amount.
const START: u64 = 0x20_0000_0000;
const SHARED_BYTES: u64 = SHARED_FRAMES * FRAME_SIZE;

/// Marks the badge of a connection. Init's badges are small numbers. The lowest
/// byte says which program it is, and the rest counts connections.
const CONNECTION: u64 = 1 << 63;

pub fn is_connection(badge: u64) -> bool {
    badge & CONNECTION != 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Connected,
    /// The program still has some of the memory mapped.
    Leaving,
}

struct Program {
    state: State,
    /// Untyped memory for everything it shares.
    region: u64,
    /// Nobody else can use it, because it changes with each connection.
    badge: u64,
    /// Zero after it's deleted. That handle is always the name server's.
    notification: Notification,
    /// Whether there are events that it doesn't know of.
    has_news: bool,
    /// How many frames it has. They are mapped one after the other.
    frames: u64,
    /// The first one that isn't in a pool yet.
    next_pool: u64,
    rings: Option<(Receiver, Sender)>,
}

pub struct Programs {
    screen: Pixels,
    flipper: Flipper,
    programs: [Program; MAX_CLIENTS],
    connections: u64,
    message: [u32; MAX_MESSAGE],
}

impl Programs {
    pub fn new(screen: Pixels, flipper: Flipper) -> Result<Self, Error> {
        let mut regions = [0; MAX_CLIENTS];
        for (client, region) in regions.iter_mut().enumerate() {
            // It can't use one of its frames itself.
            *region = make_region(MEMORY, SHARED_FRAMES + 1)?;
            // The page tables stay when the frames go. Each covers 512 pages.
            for page in (0..SHARED_FRAMES).step_by(512) {
                add_tables(MEMORY, SPACE, address(client, page))?;
            }
        }
        Ok(Self {
            screen,
            flipper,
            programs: regions.map(|region| Program {
                state: State::Free,
                region,
                badge: 0,
                notification: Notification(0),
                has_news: false,
                frames: 0,
                next_pool: RING_FRAMES,
                rings: None,
            }),
            connections: 0,
            message: [0; MAX_MESSAGE],
        })
    }

    /// Starts a connection, and returns a new handle for it. There is none if
    /// too many programs are connected.
    pub fn connect(&mut self, notification: u64) -> Result<Option<u64>, Error> {
        let mut programs = self.programs.iter_mut().zip(0..);
        let Some((program, client)) = programs.find(|(p, _)| p.state == State::Free) else {
            delete(notification)?;
            return Ok(None);
        };
        self.connections += 1;
        let badge = CONNECTION | self.connections << 8 | client;
        let connection = copy(ENDPOINT, rights::SEND | rights::GRANT, badge)?;
        *program = Program {
            state: State::Connected,
            region: program.region,
            badge,
            notification: Notification(notification),
            has_news: false,
            frames: 0,
            next_pool: RING_FRAMES,
            rings: None,
        };
        Ok(Some(connection))
    }

    /// Whose connection it is.
    fn find(&self, badge: u64) -> Option<usize> {
        let is_it = |p: &Program| p.state == State::Connected && p.badge == badge;
        self.programs.iter().position(is_it)
    }

    /// Makes one more frame that a program and Easton share, and returns its
    /// handle. Fails if the program has too many.
    pub fn add_frame(&mut self, server: &mut Server, badge: u64) -> Option<u64> {
        let client = self.find(badge)?;
        let program = &mut self.programs[client];
        if program.frames == SHARED_FRAMES {
            return None;
        }
        let frame = make(program.region, kind::FRAME).ok()?;
        let place = address(client, program.frames);
        // SAFETY: this part of the memory is unused so far, and only
        // `rt::compositor` and `Host::read` read what the program can change.
        let mapped = unsafe { map(SPACE, frame, place, access::READ_WRITE) };
        if mapped.is_err() {
            let _ = delete(frame);
            return None;
        }
        program.frames += 1;
        if program.frames == RING_FRAMES {
            // SAFETY: the frames for it were just mapped, one after the other.
            // `disconnect` drops it before it unmaps them.
            program.rings = Some(unsafe { compositor_side(address(client, 0)) });
            server.connect(client);
        }
        Some(frame)
    }

    /// Handles everything that a program asked for. Fails if it isn't
    /// connected, or not any more.
    pub fn read_requests(&mut self, server: &mut Server, badge: u64) -> bool {
        let Some(client) = self.find(badge) else {
            return false;
        };
        // Taken out, because the server also needs the rest.
        let mut message = core::mem::replace(&mut self.message, [0; MAX_MESSAGE]);
        // A program can write new requests meanwhile, but others want their turn.
        let mut words = 0;
        while words < MAX_MESSAGE {
            let Some((requests, _)) = &mut self.programs[client].rings else {
                break;
            };
            match requests.receive(&mut message) {
                Ok(Some(request)) => {
                    words += request.len();
                    // If that fails, `tidy` does the rest.
                    if server.receive(self, client, request).is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(_) => {
                    server.disconnect(self, client);
                    break;
                }
            }
        }
        self.message = message;
        server.is_connected(client)
    }

    /// Lets go of programs that ended.
    pub fn find_dead(&mut self, server: &mut Server) {
        for client in 0..MAX_CLIENTS {
            let program = &mut self.programs[client];
            if program.state != State::Connected {
                continue;
            }
            // When the memory of a program is freed, so is its notification. Using
            // it is the only way to find out. A program that wakes up for nothing
            // goes back to sleep.
            match program.notification.notify() {
                Ok(()) => {}
                Err(_) if program.rings.is_some() => server.disconnect(self, client),
                Err(_) => program.state = State::Leaving,
            }
        }
    }

    /// Tells programs about new events, and cleans up after those that the
    /// server dropped.
    pub fn tidy(&mut self, server: &Server) -> Result<(), Error> {
        for (client, program) in self.programs.iter_mut().enumerate() {
            if core::mem::take(&mut program.has_news) {
                // It may have ended.
                let _ = program.notification.notify();
            }
            if program.rings.is_some() && !server.is_connected(client) {
                program.state = State::Leaving;
            }
            if program.state == State::Leaving {
                program.leave(client)?;
            }
        }
        Ok(())
    }
}

impl Program {
    /// Frees its memory, as soon as it isn't mapped anywhere.
    fn leave(&mut self, client: usize) -> Result<(), Error> {
        self.rings = None;
        for page in 0..self.frames {
            // SAFETY: the rings are gone, and so are the pools, since the server
            // dropped the client.
            unsafe { unmap(SPACE, address(client, page)) }?;
        }
        if self.notification.0 != 0 {
            delete(self.notification.0)?;
            self.notification.0 = 0;
        }
        self.frames = 0;
        match reset(self.region) {
            Ok(()) => self.state = State::Free,
            // The next `tidy` tries again.
            Err(Error::InUse) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

/// Where a frame that is shared with a program is mapped.
fn address(client: usize, page: u64) -> u64 {
    START + client as u64 * SHARED_BYTES + page * FRAME_SIZE
}

/// Memory for a pool is a number of frames in a row. This packs the first and
/// how many there are into one number.
fn pack(first: u64, count: u64) -> u32 {
    const { assert!(SHARED_FRAMES < 1 << 16) };
    (count << 16 | first) as u32
}

fn unpack(memory: u32) -> (u64, u64) {
    (u64::from(memory & 0xffff), u64::from(memory >> 16))
}

impl Host for Programs {
    fn send(&mut self, client: usize, message: &[u32]) -> bool {
        let program = &mut self.programs[client];
        program.has_news = true;
        match &mut program.rings {
            Some((_, events)) => events.send(message),
            None => false,
        }
    }

    fn take_memory(&mut self, client: usize) -> Option<(u32, usize)> {
        let program = &mut self.programs[client];
        let (first, end) = (program.next_pool, program.frames);
        if first >= end {
            return None;
        }
        program.next_pool = end;
        let count = end - first;
        Some((pack(first, count), (count * FRAME_SIZE) as usize))
    }

    fn grow_memory(&mut self, _: usize, memory: u32, size: usize) -> bool {
        size as u64 <= unpack(memory).1 * FRAME_SIZE
    }

    /// It stays mapped until the program disconnects.
    fn drop_memory(&mut self, _: usize, _: u32) {}

    fn read(&self, client: usize, memory: u32, offset: usize, pixels: &mut [u32]) {
        let (first, count) = unpack(memory);
        assert!((offset + size_of_val(pixels)) as u64 <= count * FRAME_SIZE);
        assert!(offset.is_multiple_of(4) && first + count <= self.programs[client].frames);
        let start = (address(client, first) + offset as u64) as *const u32;
        for (i, pixel) in pixels.iter_mut().enumerate() {
            // SAFETY: that many frames are mapped there. The program can write to
            // them at any time, so this is a volatile read.
            *pixel = unsafe { start.add(i).read_volatile() };
        }
    }

    fn draw(&mut self, picture: usize, x: usize, y: usize, pixels: &[u32]) {
        self.screen.write_to(picture, x, y, pixels);
    }

    fn show(&mut self, picture: usize) {
        if self.screen.pictures() > 1 {
            let shown = self.flipper.show(picture);
            shown.expect("init granted the ports");
        }
    }
}
