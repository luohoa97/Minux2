//! The driver for the screen. It draws text and rectangles for programs, and is
//! the only one that can touch the pixels.

#![no_std]
#![no_main]

use abi::{Error, FRAME_SIZE};
use rt::{
    Extra, Message, Received,
    console::{Cells, Console, NO_CELLS},
    display::{CLEAR, FILL, MOVE, Rectangle, SHOW_CURSOR, SIZE},
    object::delete,
    screen::Pixels,
    service::{self, CALLS, EXTRAS},
    text::{self, OK, REFUSED, WRITE, WRITE_SHARED},
};

rt::entry!(main);

/// What init's service list grants.
const SCREEN: u64 = EXTRAS;
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run() -> Result<(), Error> {
    static mut CELLS: Cells = NO_CELLS;
    let cells = &raw mut CELLS;
    // SAFETY: this function runs once, and nothing else uses them.
    let cells = unsafe { &mut *cells };
    let mut console = Console::new(Pixels::map(SCREEN, SPACE, MEMORY)?, cells);
    let mut buffer = [0; FRAME_SIZE as usize];
    service::ready()?;
    let mut next = CALLS.recv_with(true)?;
    loop {
        let reply = match answer(&mut console, &next, &mut buffer) {
            Some([a, b]) => Message {
                label: OK,
                words: [a, b, 0, 0],
            },
            None => Message {
                label: REFUSED,
                ..Message::default()
            },
        };
        let extra = Extra {
            send: None,
            accept: true,
        };
        next = CALLS.reply_recv_with(reply, extra)?;
    }
}

fn answer(
    console: &mut Console<Pixels>,
    request: &Received,
    buffer: &mut [u8],
) -> Option<[u64; 2]> {
    let Message { label, words } = request.message;
    if matches!(label & 0xffff_ffff, WRITE | WRITE_SHARED) {
        console.print(text::take(SPACE, request, buffer)?);
        return Some([0; 2]);
    }
    // Uninvited capabilities must not fill up the table.
    if let Some(handle) = request.capability {
        delete(handle).ok()?;
    }
    let [a, b, c, _] = words;
    match label {
        SIZE => {
            let (width, height) = console.size();
            return Some([width.into(), height.into()]);
        }
        FILL => {
            let halves = |word: u64| (word as u32, (word >> 32) as u32);
            let ((left, top), (width, height)) = (halves(a), halves(b));
            let area = Rectangle {
                left,
                top,
                width,
                height,
            };
            console.fill(area, u32::try_from(c).ok()?);
        }
        MOVE => console.move_cursor(a, b)?,
        CLEAR => console.clear(),
        SHOW_CURSOR => console.show_cursor(a != 0),
        _ => return None,
    }
    Some([0; 2])
}
