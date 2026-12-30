//! The programs that are connected, the buffers shared with them, and the memory that
//! keeps grants alive.
//!
//! The buffers are this service's memory, so a program that ends leaves nothing
//! behind that would keep its own memory from being freed.

use crate::{ENDPOINT, MEMORY, SPACE};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use net_core::stack::{MAX_CLIENTS, MAX_GRANTS, Stack};
use rt::{
    Notification,
    loader::add_tables,
    network::{ALL_FRAMES, BUFFER_FRAMES, BUFFER_SIZE, Failure, MAX_STATES},
    object::{copy, delete, make, make_region, map, reset, unmap},
};

/// Where the buffers are. Nothing else in this program uses addresses from here on.
const START: u64 = 0x10_0000_0000;

/// Marks the badge of a connection. The lowest byte says which program it is, and
/// the rest counts connections.
const CONNECTION: u64 = 1 << 63;

pub fn is_connection(badge: u64) -> bool {
    badge & CONNECTION != 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Connected,
    /// The program may still have the buffer mapped.
    Leaving,
}

struct Program {
    state: State,
    /// Untyped memory for the buffer.
    region: u64,
    /// Nobody else can use it, because it changes with each connection.
    badge: u64,
    /// For news. It's gone when the program is.
    notification: Notification,
    /// How many frames of the buffer it has.
    frames: u64,
}

pub struct Programs {
    programs: [Program; MAX_CLIENTS],
    connections: u64,
    /// Grants that one program made for another, and a frame of whoever made it. The
    /// grant ends with that.
    shared: [Option<(u64, u64)>; MAX_GRANTS],
}

impl Programs {
    pub fn new() -> Result<Self, Error> {
        let mut regions = [0; MAX_CLIENTS];
        for (client, region) in regions.iter_mut().enumerate() {
            // It can't use one of its frames itself.
            *region = make_region(MEMORY, ALL_FRAMES + 1)?;
            // The page tables stay when the frames go.
            add_tables(MEMORY, SPACE, address(client, 0))?;
        }
        Ok(Self {
            programs: regions.map(|region| Program {
                state: State::Free,
                region,
                badge: 0,
                notification: Notification(0),
                frames: 0,
            }),
            connections: 0,
            shared: [None; MAX_GRANTS],
        })
    }

    /// Returns a new handle for the program. Takes over the notification, also if it
    /// fails.
    pub fn connect(
        &mut self,
        stack: &mut Stack,
        grant: u64,
        notification: u64,
    ) -> Result<u64, Failure> {
        let result = self.try_connect(stack, grant, notification);
        if result.is_err() {
            delete(notification)?;
        }
        result
    }

    fn try_connect(
        &mut self,
        stack: &mut Stack,
        grant: u64,
        notification: u64,
    ) -> Result<u64, Failure> {
        let free = |all: &[Program]| all.iter().position(|p| p.state == State::Free);
        let client = match free(&self.programs) {
            Some(client) => client,
            None => {
                // Maybe some have just ended.
                self.free_dead(stack)?;
                free(&self.programs).ok_or(Failure::TooManyOpen)?
            }
        };
        self.connections += 1;
        let badge = CONNECTION | self.connections << 8 | client as u64;
        stack.connect(client, grant)?;
        let connection = match copy(ENDPOINT, rights::SEND | rights::GRANT, badge) {
            Ok(connection) => connection,
            Err(error) => {
                stack.disconnect(client);
                return Err(error.into());
            }
        };
        self.programs[client] = Program {
            state: State::Connected,
            region: self.programs[client].region,
            badge,
            notification: Notification(notification),
            frames: 0,
        };
        Ok(connection)
    }

    /// Whose connection it is.
    pub fn find(&self, badge: u64) -> Option<usize> {
        let is_it = |p: &Program| p.state == State::Connected && p.badge == badge;
        self.programs.iter().position(is_it)
    }

    /// Makes one more frame of a program's buffer, and returns its handle.
    pub fn add_frame(&mut self, client: usize) -> Result<u64, Failure> {
        let program = &mut self.programs[client];
        if program.frames == ALL_FRAMES {
            return Err(Failure::BadArgument);
        }
        let frame = make(program.region, kind::FRAME)?;
        let place = address(client, program.frames);
        // SAFETY: this part of the memory is unused so far, and only `Buffer` will
        // access it.
        if let Err(error) = unsafe { map(SPACE, frame, place, access::READ_WRITE) } {
            delete(frame)?;
            return Err(error.into());
        }
        program.frames += 1;
        Ok(frame)
    }

    /// What it may do with the last frame that it got.
    pub fn access(&self, client: usize) -> u8 {
        match self.programs[client].frames {
            ..=BUFFER_FRAMES => rights::READ | rights::WRITE,
            _ => rights::READ,
        }
    }

    /// Shows a program the state of a stream, or 0 so that it asks.
    pub fn show(&self, client: usize, stream: usize, state: u8) {
        // Older programs don't ask for that page.
        if stream < MAX_STATES && self.programs[client].frames == ALL_FRAMES {
            let place = address(client, BUFFER_FRAMES) + stream as u64;
            // SAFETY: it's mapped, and there are no references to it.
            unsafe { (place as *mut u8).write_volatile(state) };
        }
    }

    /// Shows all states that changed.
    pub fn show_changes(&self, stack: &mut Stack) {
        stack.take_states(|client, stream, state| self.show(client, stream, state));
    }

    /// There is none until the program has all of it.
    pub fn buffer(&self, client: usize) -> Option<Buffer> {
        let program = &self.programs[client];
        (program.frames >= BUFFER_FRAMES).then(|| Buffer(address(client, 0)))
    }

    /// Tells programs that something happened.
    pub fn pass_on_news(&self, stack: &mut Stack) {
        self.show_changes(stack);
        for (client, program) in self.programs.iter().enumerate() {
            if stack.take_news(client) && program.state == State::Connected {
                // It may be gone, which `free_dead` finds out.
                let _ = program.notification.notify();
            }
        }
    }

    /// Lets a grant end with the memory of `frame`. Takes that over, also if it fails.
    pub fn keep_while(&mut self, grant: u64, frame: u64) -> Result<(), Failure> {
        match self.shared.iter_mut().find(|place| place.is_none()) {
            Some(place) => *place = Some((grant, frame)),
            None => {
                delete(frame)?;
                return Err(Failure::TooManyOpen);
            }
        }
        Ok(())
    }

    /// Ends the grants of programs that ended, and closes everything they had.
    pub fn free_dead(&mut self, stack: &mut Stack) -> Result<(), Error> {
        for place in &mut self.shared {
            let Some((grant, frame)) = *place else {
                continue;
            };
            if !is_there(frame) {
                stack.remove_grant(grant);
            }
            if !stack.has_grant(grant) {
                delete(frame)?;
                *place = None;
            }
        }
        for (client, program) in self.programs.iter_mut().enumerate() {
            if program.state == State::Connected
                && (!stack.is_connected(client) || program.notification.notify().is_err())
            {
                stack.disconnect(client);
                program.hide_states(client);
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
    /// The program has to ask from now on, and hears that it's over.
    fn hide_states(&self, client: usize) {
        if self.frames == ALL_FRAMES {
            let place = address(client, BUFFER_FRAMES) as *mut u8;
            // SAFETY: it's mapped, and there are no references to it.
            unsafe { place.write_bytes(0, MAX_STATES) };
        }
    }

    /// Frees its buffer, as soon as it isn't mapped anywhere.
    fn leave(&mut self, client: usize) -> Result<(), Error> {
        for page in 0..self.frames {
            // SAFETY: there is no `Buffer` between two requests.
            unsafe { unmap(SPACE, address(client, page)) }?;
        }
        self.frames = 0;
        if self.notification.0 != 0 {
            delete(self.notification.0)?;
            self.notification.0 = 0;
        }
        match reset(self.region) {
            Ok(()) => self.state = State::Free,
            // It tries again later.
            Err(Error::InUse) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }
}

/// Whether the memory of a frame wasn't freed yet. This asks to map it where something
/// else is, which can't work. If it did, its owner couldn't free it meanwhile.
fn is_there(frame: u64) -> bool {
    // SAFETY: the kernel never replaces a page.
    let result = unsafe { map(SPACE, frame, abi::START_PAGE, access::READ) };
    result == Err(Error::AlreadyMapped)
}

/// Where a part of a program's buffer is mapped.
fn address(client: usize, page: u64) -> u64 {
    START + (client as u64 * ALL_FRAMES + page) * FRAME_SIZE
}

/// What a program shares, for one request. The program can change it at any time, so
/// there are only copies of it.
pub struct Buffer(u64);

impl Buffer {
    pub fn read(&self, data: &mut [u8]) {
        assert!(data.len() <= BUFFER_SIZE);
        // SAFETY: all of it is mapped, and there are no references to it.
        unsafe { rt::files::copy(self.0 as *const u8, data.as_mut_ptr(), data.len()) };
    }

    /// Writes to the bytes from `at` on.
    pub fn write(&mut self, at: usize, data: &[u8]) {
        assert!(at <= BUFFER_SIZE && data.len() <= BUFFER_SIZE - at);
        // SAFETY: as above.
        unsafe { rt::files::copy(data.as_ptr(), (self.0 as *mut u8).add(at), data.len()) };
    }
}
