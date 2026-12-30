//! The programs that are connected, and the memory shared with them. That is this
//! service's, so a program that ends leaves nothing behind that would keep its own
//! memory from being freed.

use crate::{ENDPOINT, MAX_PROGRAMS, MEMORY, SPACE};
use abi::{Error, FRAME_SIZE, access, kind, rights};
use rt::{
    Notification,
    loader::add_tables,
    object::{copy, delete, make, make_region, map, reset, unmap},
    sound::{AT_ONCE, EVERYTHING, Sample},
};
use sound_core::{Mixer, ROOM, Volume};

/// Where the buffers are. Nothing else in this program uses addresses from here on.
const START: u64 = 0x10_0000_0000;

/// Marks the badge of a connection. The lowest byte says which program it is, and
/// the rest counts connections.
const CONNECTION: u64 = 1 << 63;

/// How many names it remembers the volume of. After that, it forgets the oldest one.
const REMEMBERED: usize = 16;

/// What a program calls itself, see `rt::sound::words_of`.
pub type Name = [u64; 4];

pub fn is_connection(badge: u64) -> bool {
    badge & CONNECTION != 0
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Free,
    Connected,
    /// The program ended, but its last sounds may still wait, and it may still have the
    /// buffer mapped.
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
    has_buffer: bool,
    /// Whether it waits until it can play more.
    wants_room: bool,
    /// For whoever changes the volume. It's another one for each connection.
    number: u64,
    name: Name,
    volume: Volume,
}

pub struct Programs {
    programs: [Program; MAX_PROGRAMS],
    connections: u64,
    /// What someone changed, the last one first. Many programs connect for each thing that they
    /// play, and all of them are as loud as the first.
    remembered: [(Name, Volume); REMEMBERED],
    /// How often anything changed that others can see.
    pub changes: u64,
}

impl Programs {
    pub fn new() -> Result<Self, Error> {
        let mut regions = [0; MAX_PROGRAMS];
        for region in &mut regions {
            // It can't use one of its frames itself.
            *region = make_region(MEMORY, 2)?;
        }
        // The page tables stay when the frames go. One is enough for all.
        add_tables(MEMORY, SPACE, START)?;
        Ok(Self {
            programs: regions.map(|region| Program {
                state: State::Free,
                region,
                badge: 0,
                notification: Notification(0),
                has_buffer: false,
                wants_room: false,
                number: 0,
                name: [0; 4],
                volume: Volume::DEFAULT,
            }),
            connections: 0,
            remembered: [([0; 4], Volume::DEFAULT); REMEMBERED],
            changes: 0,
        })
    }

    /// Returns a new handle for the program, unless there are too many. Takes over the
    /// notification, also then.
    pub fn connect(
        &mut self,
        mixer: &mut Mixer<MAX_PROGRAMS>,
        notification: Notification,
        name: Name,
    ) -> Result<Option<u64>, Error> {
        let free = |all: &[Program]| all.iter().position(|p| p.state == State::Free);
        let mut place = free(&self.programs);
        if place.is_none() {
            // Maybe some have just ended.
            self.free_dead(mixer)?;
            place = free(&self.programs);
        }
        let Some(i) = place else {
            delete(notification.0)?;
            return Ok(None);
        };
        self.connections += 1;
        let badge = CONNECTION | self.connections << 8 | i as u64;
        let connection = copy(ENDPOINT, rights::SEND | rights::GRANT, badge)?;
        let mut remembered = self.remembered.iter();
        let volume = remembered.find(|(other, _)| *other == name);
        let volume = volume.map_or(Volume::DEFAULT, |(_, volume)| *volume);
        mixer.set_program_volume(i, volume);
        self.changes += 1;
        self.programs[i] = Program {
            state: State::Connected,
            region: self.programs[i].region,
            badge,
            notification,
            has_buffer: false,
            wants_room: false,
            number: EVERYTHING + self.connections,
            name,
            volume,
        };
        Ok(Some(connection))
    }

    /// What is at a place: a number and the volume, or nothing. Fails after the last one.
    pub fn look(&self, place: usize) -> Option<Option<(u64, Volume)>> {
        let program = self.programs.get(place)?;
        let is_here = program.state == State::Connected;
        Some(is_here.then_some((program.number, program.volume)))
    }

    fn numbered(&self, number: u64) -> Option<usize> {
        let is_it = |p: &Program| p.state == State::Connected && p.number == number;
        self.programs.iter().position(is_it)
    }

    pub fn name(&self, number: u64) -> Option<Name> {
        Some(self.programs[self.numbered(number)?].name)
    }

    /// Changes how loud a program is, and all that it starts to play later.
    pub fn set_volume(
        &mut self,
        mixer: &mut Mixer<MAX_PROGRAMS>,
        number: u64,
        volume: Volume,
    ) -> Option<()> {
        let i = self.numbered(number)?;
        self.programs[i].volume = volume;
        mixer.set_program_volume(i, volume);
        let name = self.programs[i].name;
        let old = self.remembered.iter().position(|(other, _)| *other == name);
        self.remembered[..=old.unwrap_or(REMEMBERED - 1)].rotate_right(1);
        self.remembered[0] = (name, volume);
        self.changes += 1;
        Some(())
    }

    /// Whose connection it is.
    pub fn find(&self, badge: u64) -> Option<usize> {
        let is_it = |p: &Program| p.state == State::Connected && p.badge == badge;
        self.programs.iter().position(is_it)
    }

    /// Makes a program's buffer, and returns its handle. There is only one.
    pub fn add_buffer(&mut self, i: usize) -> Result<Option<u64>, Error> {
        let program = &mut self.programs[i];
        if program.has_buffer {
            return Ok(None);
        }
        let frame = make(program.region, kind::FRAME)?;
        // SAFETY: this part of the memory is unused so far, and only `samples` will
        // access it.
        unsafe { map(SPACE, frame, address(i), access::READ_WRITE) }?;
        program.has_buffer = true;
        Ok(Some(frame))
    }

    /// The first samples in a program's buffer. It can change them at any time.
    pub fn samples(&self, i: usize, count: usize) -> Option<impl Iterator<Item = Sample> + use<>> {
        assert!(count <= AT_ONCE);
        let start = address(i) as *const Sample;
        self.programs[i].has_buffer.then(|| {
            // SAFETY: it's mapped, inside the buffer, and there are no references to it.
            (0..count).map(move |at| unsafe { start.add(at).read_volatile() })
        })
    }

    pub fn set_wants_room(&mut self, i: usize, wants_room: bool) {
        self.programs[i].wants_room = wants_room;
    }

    /// Tells the programs that wait for it that they can play more.
    pub fn tell_about_room(&mut self, mixer: &Mixer<MAX_PROGRAMS>) {
        for (i, program) in self.programs.iter_mut().enumerate() {
            if program.wants_room
                && program.state == State::Connected
                && mixer.waiting(i) <= ROOM / 2
            {
                program.wants_room = false;
                // It may be gone, which `free_dead` finds out.
                let _ = program.notification.notify();
            }
        }
    }

    /// Makes the places of programs that ended free again, once their last sounds were
    /// played.
    pub fn free_dead(&mut self, mixer: &mut Mixer<MAX_PROGRAMS>) -> Result<(), Error> {
        for (i, program) in self.programs.iter_mut().enumerate() {
            // Setting no new bits could wake it for nothing, but that's harmless.
            if program.state == State::Connected && program.notification.notify().is_err() {
                program.state = State::Leaving;
                self.changes += 1;
            }
            if program.state == State::Leaving && mixer.waiting(i) == 0 {
                program.leave(i)?;
            }
        }
        Ok(())
    }
}

impl Program {
    /// Frees its buffer, as soon as it isn't mapped anywhere.
    fn leave(&mut self, i: usize) -> Result<(), Error> {
        if self.has_buffer {
            // SAFETY: nothing reads it between two requests.
            unsafe { unmap(SPACE, address(i)) }?;
            self.has_buffer = false;
        }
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

/// Where a program's buffer is mapped.
fn address(program: usize) -> u64 {
    START + program as u64 * FRAME_SIZE
}
