//! The mouse that QEMU has next to the PS/2 one, called vmmouse. It says where the
//! pointer is instead of how far it moved. So QEMU doesn't have to hold on to the
//! real pointer, which it can't do on Wayland desktops.
//!
//! It announces news through the PS/2 mouse: that one moves by one to the right for each.
//! Other movements of the PS/2 mouse are real. QEMU sends them there when it has none of
//! the positions, for example from its monitor, while the buttons still come from here.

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
/// As many events as can wait.
const MOST_NEWS: i32 = (QUEUE / PACKET).cast_signed();

pub struct Mouse {
    ports: u64,
    /// The last one it told. Its button events repeat that, even if the PS/2 mouse moved the
    /// pointer since.
    position: (u32, u32),
    /// How many events the PS/2 mouse hasn't announced yet.
    news: i32,
}

pub enum Moved {
    /// From the left and from the top, from 0 to 0xffff.
    To(u32, u32),
    /// To the right and down.
    By(i32, i32),
}

pub struct Event {
    pub moved: Option<Moved>,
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
            news: 0,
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
        // If the mouse moves right now, its events can come before the answer.
        loop {
            if mouse.waiting()? == 0 {
                return Ok(None);
            }
            if mouse.ask(DATA, 1)?[0] == VERSION {
                break;
            }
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
        self.news = (self.news + 1).min(MOST_NEWS);
        let moved = if flags & RELATIVE != 0 {
            Some(Moved::By(x.cast_signed(), y.cast_signed()))
        } else if (x, y) != self.position {
            self.position = (x, y);
            Some(Moved::To(x, y))
        } else {
            None
        };
        Ok(Some(Event {
            moved,
            buttons: bit(0x20, 1 << 0) | bit(0x10, 1 << 1) | bit(0x08, 1 << 2),
            wheel: wheel.cast_signed(),
        }))
    }

    /// Takes how far the PS/2 mouse moved, to the right and down, and returns it without what
    /// only announced events from here. Those have to be read first.
    pub fn without_news(&mut self, (right, down): (i32, i32)) -> (i32, i32) {
        let only_news = right.clamp(0, self.news);
        self.news -= only_news;
        (right - only_news, down)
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
