//! The driver for the screen and the graphics card. It shows the pictures of the compositor,
//! as [`rt::gpu`] says, and nobody else can do that.
//!
//! If the card has 3D commands, [other programs](programs) can use those, as [`rt::gpu3d`]
//! says. They can't see or change anything on the screen.
//!
//! With the graphics card of a virtual machine, it uses [that](card), and the picture gets as
//! large as the window that someone looks at it in. Otherwise it uses the
//! [picture that the bootloader set up](plain), which also works on other computers.
//!
//! Since the card reads memory by itself, this driver is as trusted as the kernel. That's why
//! the compositor isn't the driver.

#![no_std]
#![no_main]

mod card;
mod plain;
mod programs;

use abi::{Error, FRAME_SIZE, access};
use card::{Card, Late, Pieces};
use core::num::NonZeroU32;
use plain::Plain;
use programs::{FIRST_PICTURE, Programs, is_for_programs};
use rt::{
    Extra, Log, Message, Received,
    display::Color,
    gpu::{
        Area, BUSY, DRAW, EXPECT, FORGET, FRAME, MOST_FRAMES, OK, PICTURE, REFUSED, SHOW, SIZE,
        frames_for, possible_size,
    },
    loader::add_tables,
    object::{delete, frame_address, map, unmap},
    pool::{Account, Supply},
    reply_with,
    service::{self, CALLS, EXTRAS},
    start,
};
use virtio::{LOCATION, Location, Problem};

rt::entry!(main);

/// What init's service list grants.
const REGISTERS: u64 = EXTRAS;
const DMA: u64 = EXTRAS + 1;
const SCREEN: u64 = EXTRAS + 2;
const FLIP_PORTS: u64 = EXTRAS + 3;
const SPACE: u64 = EXTRAS + 4;
const MEMORY: u64 = EXTRAS + 5;
const LOG: Log = Log(EXTRAS + 6);
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 7;
const POOL: Account = Account(EXTRAS + 8);

/// Where pictures are mapped, one after another. Nothing else here uses addresses from here
/// on.
const PICTURES: u64 = 0x11_0000_0000;

const fn address(place: u64, page: u64) -> u64 {
    PICTURES + (place * MOST_FRAMES + page) * FRAME_SIZE
}

#[expect(clippy::large_enum_variant, reason = "there is only one")]
enum Output {
    Card(Card),
    Plain(Plain),
}

struct Picture {
    number: u32,
    size: (u32, u32),
    /// Whether the card knows it, and whether it shows it.
    is_made: bool,
    is_shown: bool,
}

struct Driver {
    output: Output,
    /// How large a picture should be.
    size: (u32, u32),
    picture: Option<Picture>,
    /// An older picture that the card still shows.
    old: Option<u32>,
    last_number: u32,
    /// Which of the two places has the picture. Frames for a new one go to the other.
    place: u64,
    /// How many frames are mapped in each.
    mapped: [u64; 2],
    /// Where they are, for the card.
    pieces: &'static mut [Pieces; 2],
}

/// Why a call doesn't get what it wants.
enum Failure {
    Refused,
    Busy,
}

impl From<Error> for Failure {
    fn from(_: Error) -> Self {
        Self::Refused
    }
}

impl From<Late> for Failure {
    fn from(_: Late) -> Self {
        Self::Busy
    }
}

fn main(_: usize) -> u64 {
    let Err(error) = run();
    1 + error as u64
}

fn run() -> Result<core::convert::Infallible, Error> {
    static mut PIECES: [Pieces; 2] = [Pieces::EMPTY; 2];
    let pieces = &raw mut PIECES;
    // SAFETY: this function runs once, and nothing else uses them.
    let pieces = unsafe { &mut *pieces };
    let (output, size) = find_output()?;
    let mut driver = Driver {
        output,
        size: possible_size(size.0, size.1),
        picture: None,
        old: None,
        last_number: FIRST_PICTURE,
        place: 0,
        mapped: [0; 2],
        pieces,
    };
    static mut PROGRAMS: Programs = Programs::EMPTY;
    let programs = &raw mut PROGRAMS;
    // SAFETY: as above.
    let programs = unsafe { &mut *programs };
    programs.set_up(Supply::new(POOL));
    service::ready()?;
    loop {
        let next = match programs.patience().and_then(NonZeroU32::new) {
            Some(limit) => CALLS.recv_for(true, limit),
            None => CALLS.recv_with(true),
        };
        match next {
            Ok(request) => driver.reply(request, programs)?,
            Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
        if let Output::Card(card) = &mut driver.output {
            programs.look(card)?;
        }
    }
}

/// Uses the card if there is one that works, and otherwise what the bootloader set up.
fn find_output() -> Result<(Output, (u32, u32)), Error> {
    if let Some(location) = start::variable(LOCATION).and_then(Location::parse) {
        let card = Card::set_up(location).and_then(|mut card| {
            let size = card.size().map_err(|Late| Problem::Unsupported)?;
            Ok((card, size))
        });
        match card {
            Ok((card, size)) => {
                let more = if card.kind().is_some() {
                    ", also for 3D"
                } else {
                    ""
                };
                let _ = LOG.line(format_args!("gpu: using the graphics card{more}"));
                // Nobody looks yet.
                return Ok((Output::Card(card), size.unwrap_or((1280, 800))));
            }
            Err(problem) => {
                let _ = LOG.line(format_args!(
                    "gpu: can't use the graphics card: {problem:?}"
                ));
            }
        }
    }
    let plain = Plain::set_up()?;
    let _ = LOG.line(format_args!("gpu: using the picture from the bootloader"));
    let size = plain.size();
    Ok((Output::Plain(plain), size))
}

impl Driver {
    fn reply(&mut self, mut request: Received, programs: &mut Programs) -> Result<(), Error> {
        let (message, send) = if is_for_programs(request.badge) {
            let card = match &mut self.output {
                Output::Card(card) => Some(card),
                Output::Plain(_) => None,
            };
            let Received { badge, message, .. } = request;
            programs.answer(badge, message, &mut request.capability, card)
        } else {
            let (label, [a, b, c]) = match self.answer(&request, programs) {
                Ok(words) => (OK, words),
                Err(Failure::Refused) => (REFUSED, [0; 3]),
                Err(Failure::Busy) => (BUSY, [0; 3]),
            };
            let words = [a, b, c, 0];
            (Message { label, words }, None)
        };
        let extra = Extra {
            send,
            accept: false,
        };
        // The caller may be gone.
        let _ = reply_with(message, extra);
        // Frames are mapped by now.
        let sent = send.map(|(handle, _)| handle);
        for handle in [request.capability, sent].into_iter().flatten() {
            delete(handle)?;
        }
        Ok(())
    }

    fn answer(
        &mut self,
        request: &Received,
        programs: &mut Programs,
    ) -> Result<[u64; 3], Failure> {
        let Message { label, words } = request.message;
        match (label, request.capability) {
            (SIZE, None) => {
                self.look_at_size()?;
                let number = self.picture.as_ref().map_or(0, |picture| picture.number);
                Ok([self.size.0.into(), self.size.1.into(), number.into()])
            }
            (FRAME, Some(frame)) => self.add_frame(words[0], frame),
            (PICTURE, None) => {
                let side = |word| u32::try_from(word).map_err(|_| Failure::Refused);
                self.replace((side(words[0])?, side(words[1])?))
            }
            (DRAW, None) => {
                if programs.is_shown()
                    && let Some(picture) = &mut self.picture
                {
                    picture.is_shown = false;
                }
                let result = self.draw(words.map(Area::from_word))?;
                if self.picture.as_ref().is_some_and(|p| p.is_shown) {
                    programs.hide();
                }
                Ok(result)
            }
            (EXPECT, None) => Ok([programs.expect_for_screen()?, 0, 0]),
            (SHOW, None) => {
                let Output::Card(card) = &mut self.output else {
                    return Err(Failure::Refused);
                };
                let size = ((words[1] >> 32) as u32, words[1] as u32);
                let is_first = !programs.is_shown();
                programs.show(words[0], size, Area::from_word(words[2]), card)?;
                if is_first {
                    let _ = LOG.line(format_args!("gpu: the screen shows pictures of the card"));
                }
                Ok([0; 3])
            }
            (FORGET, None) => programs.forget_for_screen(words[0]).map(|()| [0; 3]),
            _ => Err(Failure::Refused),
        }
    }

    fn look_at_size(&mut self) -> Result<(), Failure> {
        if let Output::Card(card) = &mut self.output
            && card.size_changed()
            // Without a size, nobody looks at the moment.
            && let Some((width, height)) = card.size()?
        {
            self.size = possible_size(width, height);
        }
        Ok(())
    }

    /// Lets go of the frames in a place. The card must not use them any more.
    fn free(&mut self, place: u64) -> Result<(), Error> {
        for page in 0..self.mapped[place as usize] {
            // SAFETY: only `draw` uses it, for a picture that is there.
            unsafe { unmap(SPACE, address(place, page)) }?;
        }
        self.mapped[place as usize] = 0;
        self.pieces[place as usize].clear();
        Ok(())
    }

    fn add_frame(&mut self, page: u64, frame: u64) -> Result<[u64; 3], Failure> {
        let place = 1 - self.place;
        if page == 0 {
            // The last one may not have been finished.
            self.free(place)?;
        }
        if page != self.mapped[place as usize] || page == MOST_FRAMES {
            return Err(Failure::Refused);
        }
        if matches!(self.output, Output::Card(_)) {
            let physical = frame_address(DMA, frame)?;
            if !self.pieces[place as usize].add(physical) {
                return Err(Failure::Refused);
            }
        }
        let to = address(place, page);
        // Also with a card, because nobody can use the memory for anything else as long as
        // it's mapped here.
        // SAFETY: nothing uses the address, and there are never references to it.
        let map = || unsafe { map(SPACE, frame, to, access::READ) };
        match map() {
            Err(Error::NoPageTable) => {
                add_tables(MEMORY, SPACE, to)?;
                map()?;
            }
            result => result?,
        }
        self.mapped[place as usize] += 1;
        Ok([0; 3])
    }

    /// Uses the frames that came last for a new picture, and lets go of the old ones.
    fn replace(&mut self, size: (u32, u32)) -> Result<[u64; 3], Failure> {
        let place = 1 - self.place;
        if possible_size(size.0, size.1) != size
            || self.mapped[place as usize] != frames_for(size.0, size.1)
        {
            return Err(Failure::Refused);
        }
        if let (Output::Card(card), Some(picture)) = (&mut self.output, &self.picture) {
            // Until this is done, the card could still read the old frames.
            card.detach(picture.number)?;
            if picture.is_shown {
                self.old = Some(picture.number);
            } else {
                card.destroy(picture.number)?;
            }
        }
        self.picture = None;
        self.free(self.place)?;
        self.place = place;
        // Never 0, which means that there is none, and never one of a program's resources.
        self.last_number = self.last_number.wrapping_add(1).max(FIRST_PICTURE);
        self.picture = Some(Picture {
            number: self.last_number,
            size,
            is_made: false,
            is_shown: false,
        });
        Ok([self.last_number.into(), 0, 0])
    }

    fn draw(&mut self, mut areas: [Area; 4]) -> Result<[u64; 3], Failure> {
        let picture = self.picture.as_mut().ok_or(Failure::Refused)?;
        let (width, height) = picture.size;
        let all = Area {
            left: 0,
            top: 0,
            right: width as u16,
            bottom: height as u16,
        };
        let is_inside =
            |area: &Area| area.is_empty() || area.right <= all.right && area.bottom <= all.bottom;
        if !areas.iter().all(is_inside) {
            return Err(Failure::Refused);
        }
        if !picture.is_shown {
            areas = [all, Area::default(), Area::default(), Area::default()];
        }
        if areas.iter().all(|area| area.is_empty()) {
            return Ok([0; 3]);
        }
        match &mut self.output {
            Output::Card(card) => {
                if !picture.is_made {
                    let pieces = &self.pieces[self.place as usize];
                    if !card.create(picture.number, picture.size, pieces)? {
                        return Err(Failure::Refused);
                    }
                    picture.is_made = true;
                }
                if !card.draw(picture.number, picture.size, areas, !picture.is_shown)? {
                    // The next try starts over.
                    (picture.is_made, picture.is_shown) = (false, false);
                    return Err(Failure::Refused);
                }
                picture.is_shown = true;
                if let Some(old) = self.old {
                    card.destroy(old)?;
                    self.old = None;
                }
            }
            Output::Plain(plain) => {
                let start = address(self.place, 0) as *const Color;
                // SAFETY: the areas are in the picture, and all of that is mapped.
                unsafe { plain.draw(start, width, areas) };
                picture.is_shown = true;
            }
        }
        Ok([0; 3])
    }
}
