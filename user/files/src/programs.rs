//! The programs that are connected, and the buffers shared with them.
//!
//! All of the memory is this service's, so a program that ends leaves nothing
//! behind that would keep its own memory from being freed.

use crate::{ENDPOINT, MEMORY, SPACE, disk::AnyDisk, memory::Heap};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use files_core::server::Server;
use rt::{
    Notification,
    files::{BUFFER_FRAMES, BUFFER_SIZE, Buffer, Failure, SERVICE_SHIFT},
    loader::add_tables,
    object::{copy, delete, make, make_region, map, reset, unmap},
};

/// How many can be connected at the same time. Each takes two capabilities, and a buffer from
/// what the service list gives this program.
pub const MAX_PROGRAMS: usize = 96;

/// Where the buffers are. Nothing else in this program uses addresses from here
/// on, up to where [`Heap`] starts.
const START: u64 = 0x10_0000_0000;

/// Marks the badge of a connection. The lowest byte says which program it is, the bits from
/// [`SERVICE_SHIFT`] on which file service this is, and those between count connections.
const CONNECTION: u64 = 1 << 63;

pub fn is_connection(badge: u64) -> bool {
    badge & CONNECTION != 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Connected,
    /// The program still has the buffer mapped.
    Leaving,
}

struct Program {
    state: State,
    /// Untyped memory for the buffer.
    region: u64,
    /// Nobody else can use it, because it changes with each connection.
    badge: u64,
    notification: Notification,
    /// How many frames of the buffer it has.
    frames: u64,
    /// Whether it expects a grant.
    invites: bool,
    /// What the last grant opened that joined since the program expected one.
    adopted: Option<u64>,
}

pub struct Programs {
    programs: [Program; MAX_PROGRAMS],
    connections: u64,
    /// The number of this file service.
    service: u64,
}

/// There are fewer file services than this.
pub const MAX_SERVICE: u64 = 1 << 13;

pub struct New {
    pub client: usize,
    /// The program needs it to say where another grant belongs. It's no secret.
    pub number: u64,
    /// A new handle.
    pub connection: u64,
}

impl Programs {
    pub fn new(service: u64) -> Result<Self, Error> {
        assert!(service < MAX_SERVICE);
        let mut regions = [0; MAX_PROGRAMS];
        for (client, region) in regions.iter_mut().enumerate() {
            // It can't use one of its frames itself.
            *region = make_region(MEMORY, BUFFER_FRAMES + 1)?;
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
                invites: false,
                adopted: None,
            }),
            connections: 0,
            service,
        })
    }

    /// Takes over the notification, also if it fails.
    pub fn connect(
        &mut self,
        server: &mut Server<Heap, AnyDisk>,
        notification: u64,
    ) -> Result<New, Failure> {
        let free = |all: &[Program]| all.iter().position(|p| p.state == State::Free);
        let mut client = free(&self.programs);
        if client.is_none() {
            // Maybe some have just ended.
            self.free_dead(server)?;
            client = free(&self.programs);
        }
        let Some(client) = client else {
            delete(notification)?;
            return Err(Failure::TooManyOpen);
        };
        self.connections += 1;
        let number = self.service << SERVICE_SHIFT | self.connections << 8 | client as u64;
        let badge = CONNECTION | number;
        let connection = match copy(ENDPOINT, rights::SEND | rights::GRANT, badge) {
            Ok(connection) => connection,
            Err(error) => {
                delete(notification)?;
                return Err(error.into());
            }
        };
        self.programs[client] = Program {
            state: State::Connected,
            region: self.programs[client].region,
            badge,
            notification: Notification(notification),
            frames: 0,
            invites: false,
            adopted: None,
        };
        Ok(New {
            client,
            number,
            connection,
        })
    }

    /// Whose connection it is.
    pub fn find(&self, badge: u64) -> Option<usize> {
        let is_it = |p: &Program| p.state == State::Connected && p.badge == badge;
        self.programs.iter().position(is_it)
    }

    /// Makes one more frame of a program's buffer, and returns its handle.
    pub fn add_frame(&mut self, client: usize) -> Result<u64, Failure> {
        let program = &mut self.programs[client];
        if program.frames == BUFFER_FRAMES {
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

    /// There is none until the program has all of it.
    pub fn buffer(&self, client: usize) -> Option<Buffer> {
        let program = &self.programs[client];
        (program.frames == BUFFER_FRAMES).then(|| {
            // SAFETY: all of it is mapped, until the program leaves. The callers only
            // use it for one request.
            unsafe { Buffer::new(address(client, 0)) }
        })
    }

    pub fn invite(&mut self, client: usize) {
        let program = &mut self.programs[client];
        program.invites = true;
        program.adopted = None;
    }

    /// Keeps what a grant opened, for a program that doesn't trust whoever it's from.
    pub fn set_adopted(&mut self, client: usize, open: u64) {
        self.programs[client].adopted = Some(open);
    }

    pub fn adopted(&self, client: usize) -> Option<u64> {
        self.programs[client].adopted
    }

    /// Whether a connection with this number would be from this file service.
    pub fn is_own(&self, number: u64) -> bool {
        number >> SERVICE_SHIFT == self.service
    }

    /// Finds who expects a grant, by the connection's number. That works once.
    pub fn take_invitation(&mut self, number: u64) -> Option<usize> {
        let client = self.find(CONNECTION | number)?;
        core::mem::take(&mut self.programs[client].invites).then_some(client)
    }

    pub fn disconnect(&mut self, server: &mut Server<Heap, AnyDisk>, client: usize) {
        server.disconnect(client);
        self.programs[client].state = State::Leaving;
    }

    /// Closes everything of programs that ended.
    pub fn free_dead(&mut self, server: &mut Server<Heap, AnyDisk>) -> Result<(), Error> {
        for client in 0..MAX_PROGRAMS {
            let program = &self.programs[client];
            // When the memory of a program is freed, so is its notification. Using it
            // is the only way to find out.
            if program.state == State::Connected && program.notification.notify().is_err() {
                self.disconnect(server, client);
            }
            if self.programs[client].state == State::Leaving {
                self.programs[client].leave(client)?;
            }
        }
        Ok(())
    }
}

impl Program {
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

/// Where a part of a program's buffer is mapped.
fn address(client: usize, page: u64) -> u64 {
    const { assert!(START + (MAX_PROGRAMS * BUFFER_SIZE) as u64 <= crate::memory::START) };
    START + client as u64 * BUFFER_SIZE as u64 + page * FRAME_SIZE
}
