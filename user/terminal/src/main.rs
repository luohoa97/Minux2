//! A terminal: it draws the text that programs write, and hands them what someone
//! types. It has no idea what a shell is.
//!
//! With 0 as the argument it has the whole screen, and with 1 a window.

#![no_std]
#![no_main]

mod draw;
mod place;

use abi::{Error, FRAME_SIZE};
use core::num::NonZeroU32;
use draw::{MAX_COLUMNS, MAX_ROWS, Picture};
use place::Place;
use rt::{
    Event, Extra, Message, Received, clock,
    service::{self, CALLS, EXTRAS},
    terminal::{Answer, Input, message, reply_and_forget},
    text::{self, OK, REFUSED},
};
use vt::{Key, Screen};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;
const OWN_ENDPOINT: u64 = EXTRAS + 2;
/// Only without windows.
const SCREEN: u64 = EXTRAS + 3;

/// How long new text can wait for more, in milliseconds. Drawing takes time, so this
/// draws it together.
const DRAW_WITHIN: u64 = 10;

fn main(argument: usize) -> u64 {
    match run(argument != 0) {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run(in_window: bool) -> Result<(), Error> {
    static mut TEXT: Screen<MAX_COLUMNS, MAX_ROWS> = Screen::new();
    static mut PICTURE: Picture = Picture::new();
    static mut INPUT: Input = Input::new();
    let (text, picture, input) = (&raw mut TEXT, &raw mut PICTURE, &raw mut INPUT);
    // SAFETY: this function runs once, and nothing else uses them.
    let (screen, picture, input) = unsafe { (&mut *text, &mut *picture, &mut *input) };
    let mut place = if in_window {
        Place::window()?
    } else {
        Place::whole_screen()?
    };
    let (columns, rows) = place.size();
    screen.set_size(columns, rows);
    let mut buffer = [0; FRAME_SIZE as usize];
    service::ready()?;

    // When to draw what changed.
    let mut due = Some(clock());
    let mut look_for_keys = true;
    loop {
        while look_for_keys && let Some(key) = place.next_key()? {
            if key == Key::CLOSE {
                // Init ends the programs that used this terminal.
                return place.close();
            }
            input.push(key.encode(screen.application_keys()).bytes());
        }
        let now = clock();
        if due.is_some_and(|due| now >= due) {
            place.draw(screen, picture)?;
            due = None;
        }
        let next = [due, place.next_repeat()].into_iter().flatten().min();
        let limit = next.map(|next| {
            let left = next.saturating_sub(now).clamp(1, u32::MAX.into()) as u32;
            NonZeroU32::new(left).expect("it's at least 1")
        });
        look_for_keys = true;
        match CALLS.recv_or_wait(true, place.events(), limit) {
            Ok(Event::Bits(_)) | Err(Error::TimedOut) => {}
            Ok(Event::Call(request)) => {
                look_for_keys = false;
                let (reply, extra) = match input.answer(&request, OWN_ENDPOINT) {
                    Answer::Reply(message, extra) => (message, extra),
                    Answer::Size => {
                        let (columns, rows) = screen.size();
                        (
                            message(OK, [columns as u64, rows as u64, 0, 0]),
                            Extra::default(),
                        )
                    }
                    Answer::End => {
                        place.close()?;
                        return reply_and_forget(message(OK, [0; 4]), Extra::default());
                    }
                    Answer::Other => {
                        due = due.or(Some(clock() + DRAW_WITHIN));
                        (
                            write(screen, input, &request, &mut buffer),
                            Extra::default(),
                        )
                    }
                };
                reply_and_forget(reply, extra)?;
            }
            Err(error) => return Err(error),
        }
    }
}

fn write(
    screen: &mut Screen<MAX_COLUMNS, MAX_ROWS>,
    input: &mut Input,
    request: &Received,
    buffer: &mut [u8],
) -> Message {
    let label = match text::take(SPACE, request, buffer) {
        Some(text) => {
            screen.write(text, &mut |answer| input.push(answer));
            OK
        }
        None => REFUSED,
    };
    message(label, [0; 4])
}
