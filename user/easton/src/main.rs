//! Easton, the compositor. It has the screen, and gives every program windows
//! of its own. The rules for those are in `easton-core`. This half moves
//! messages and pixels between them, the screen and the programs, as
//! [`rt::compositor`] describes.
//!
//! The lower half of the argument is the badge of the input driver. Nobody else
//! can say that a key was pressed. The upper half is a key that makes it crash,
//! for tests, or zero.

#![no_std]
#![no_main]

mod programs;

use abi::{Error, rights};
use core::num::NonZeroU32;
use easton_core::server::{MAX_PICTURES, Server};
use programs::{Programs, is_connection};
use rt::{
    Extra, Message, Received, clock,
    compositor::{
        BUTTON, CONNECT, FRAME, INPUT, KEY, MOTION, OK, POSITION, POSITION_END, REFUSED, WAKE,
        WHEEL,
    },
    object::{delete, screen},
    reply_with,
    screen::{Flipper, Pixels},
    service::{self, CALLS, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const SCREEN: u64 = EXTRAS;
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;
/// This program's own endpoint, to make connections from.
const ENDPOINT: u64 = EXTRAS + 3;
const FLIP_PORTS: u64 = EXTRAS + 4;

/// How many milliseconds are between two frames, if there is something to draw.
const FRAME_TIME: u64 = 20;
/// How often it looks for programs that are gone, in milliseconds.
const CHECK_EVERY: u64 = 500;

fn main(argument: usize) -> u64 {
    let argument = argument as u64;
    match run(argument & 0xffff_ffff, argument >> 32) {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run(driver: u64, crash_key: u64) -> Result<(), Error> {
    let size = screen(SCREEN)?;
    // Too large for the stack.
    static mut SERVER: Server = Server::new(1, 1);
    let server = &raw mut SERVER;
    // SAFETY: this function runs once, and nothing else uses it.
    let server = unsafe { &mut *server };
    let pixels = Pixels::map_pictures(SCREEN, SPACE, MEMORY, MAX_PICTURES as u64)?;
    let (width, height) = (size.width as usize, size.height as usize);
    server.resize(width, height, pixels.pictures());
    let flipper = Flipper::new(FLIP_PORTS, &pixels)?;
    let mut programs = Programs::new(pixels, flipper)?;
    service::ready()?;

    let (mut next_frame, mut next_check) = (0, 0);
    loop {
        let now = clock();
        if server.needs_frame() && now >= next_frame {
            server.frame(&mut programs, now as u32);
            next_frame = now + FRAME_TIME;
        }
        if now >= next_check {
            programs.find_dead(server);
            next_check = now + CHECK_EVERY;
        }
        programs.tidy(server)?;

        let next = match server.needs_frame() {
            true => next_check.min(next_frame),
            false => next_check,
        };
        let left = next.saturating_sub(clock()).max(1) as u32;
        let left = NonZeroU32::new(left).expect("it's at least 1");
        match CALLS.recv_for(true, left) {
            Ok(request) if crash_key != 0 && request.message.words[..2] == [KEY, crash_key] => {
                panic!("this is only a test")
            }
            Ok(request) => answer(server, &mut programs, &request, driver)?,
            Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
    }
}

fn answer(
    server: &mut Server,
    programs: &mut Programs,
    request: &Received,
    driver: u64,
) -> Result<(), Error> {
    let badge = request.badge;
    let mut unused = request.capability;
    // A capability for the caller, and the rights to pass on.
    let mut send = None;
    let done = match request.message.label {
        CONNECT if !is_connection(badge) => match unused.take() {
            Some(notification) => {
                let connection = programs.connect(notification)?;
                send = connection.map(|connection| (connection, rights::SEND));
                connection.is_some()
            }
            None => false,
        },
        FRAME => {
            let frame = programs.add_frame(server, badge);
            send = frame.map(|frame| (frame, rights::READ | rights::WRITE));
            frame.is_some()
        }
        WAKE => programs.read_requests(server, badge),
        INPUT if badge == driver => input(server, programs, request.message.words).is_some(),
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

fn input(server: &mut Server, programs: &mut Programs, [what, a, b, _]: [u64; 4]) -> Option<()> {
    let time = clock() as u32;
    match what {
        KEY => server.key(programs, time, u8::try_from(a).ok()?, b != 0),
        MOTION => {
            let distance = |word: u64| i32::try_from(word.cast_signed()).ok();
            server.motion(programs, time, distance(a)?, distance(b)?);
        }
        POSITION => {
            let (width, height) = server.size();
            // To the nearest pixel, because the driver's numbers were cut off.
            let pixel = |place: u64, size: i32| {
                let place = place.min(POSITION_END) * u64::from(size.unsigned_abs());
                ((place + POSITION_END / 2) / POSITION_END) as i32
            };
            server.move_to(programs, time, pixel(a, width), pixel(b, height));
        }
        // Its windows have nothing to scroll.
        WHEEL => {}
        BUTTON => server.button(programs, time, u32::try_from(a).ok()?, b != 0),
        _ => return None,
    }
    Some(())
}
