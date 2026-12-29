//! The mouse that QEMU has next to the PS/2 one, called vmmouse. It says where the
//! pointer is instead of how far it moved. So QEMU doesn't have to hold on to the
//! real pointer, which it can't do on Wayland desktops.
//!
//! It announces news through the PS/2 mouse, with movements that mean nothing.

use abi::Error;
use rt::object::port_exchange;

const PORT: u16 = 0x5658;
const MAGIC: u32 = 0x564d_5868;

const GET_VERSION: u32 = 10;
const DATA: u32 = 39;
const STATUS: u32 = 40;
const COMMAND: u32 = 41;

/// For [`COMMAND`].
const TURN_ON: u32 = 0x4541_4552;
const REQUEST_ABSOLUTE: u32 = 0x5342_4152;

/// The answer to [`TURN_ON`].
const VERSION: u32 = 0x3442_554a;

/// The most words that can wait.
const QUEUE: u32 = 1024;
const PACKET: u32 = 4;

pub struct Mouse {
    ports: u64,
    position: (u32, u32),
}

pub struct Event {
    /// From 0 to 0xffff, if it changed.
    pub position: Option<(u32, u32)>,
    /// As in [`crate::decode::Movement`].
    pub buttons: u8,
    pub wheel: i32,
}

impl Mouse {
    /// Turns it on, if there is one.
    pub fn set_up(ports: u64) -> Result<Option<Self>, Error> {
        let mouse = Self {
            ports,
            position: (0, 0),
        };
        let [_, magic, ..] = mouse.ask(GET_VERSION, 0)?;
        if magic != MAGIC {
            return Ok(None);
        }
        // An earlier driver may have left some.
        for _ in 0..mouse.waiting()? {
            mouse.ask(DATA, 1)?;
        }
        mouse.ask(COMMAND, TURN_ON)?;
        if mouse.waiting()? != 1 || mouse.ask(DATA, 1)?[0] != VERSION {
            return Ok(None);
        }
        mouse.ask(COMMAND, REQUEST_ABSOLUTE)?;
        Ok(Some(mouse))
    }

    pub fn next(&mut self) -> Result<Option<Event>, Error> {
        const RELATIVE: u32 = 1 << 16;
        if self.waiting()? < PACKET {
            return Ok(None);
        }
        let [flags, x, y, wheel] = self.ask(DATA, PACKET)?;
        let bit = |theirs, ours| if flags & theirs != 0 { ours } else { 0 };
        let moved = flags & RELATIVE == 0 && (x, y) != self.position;
        if moved {
            self.position = (x, y);
        }
        Ok(Some(Event {
            position: moved.then_some((x, y)),
            buttons: bit(0x20, 1 << 0) | bit(0x10, 1 << 1) | bit(0x08, 1 << 2),
            wheel: wheel.cast_signed(),
        }))
    }

    /// How many words it has.
    fn waiting(&self) -> Result<u32, Error> {
        let [status, ..] = self.ask(STATUS, 0)?;
        Ok((status & 0xffff).min(QUEUE))
    }

    fn ask(&self, command: u32, argument: u32) -> Result<[u32; 4], Error> {
        port_exchange(self.ports, PORT, [MAGIC, argument, command])
    }
}
