//! The driver for a PS/2 keyboard with the US layout.

#![no_std]
#![no_main]

mod decode;

use abi::{Error, kind, rights};
use core::num::NonZeroU32;
use decode::Decoder;
use rt::{
    Message, Notification, clock,
    keyboard::{Key, MAX_WAIT, NOTHING, OK, READ, REFUSED},
    object::{acknowledge, bind, copy, make, port_read, port_write},
    service::{self, CALLS, EXTRAS},
    sleep,
};

rt::entry!(main);

/// What init's service list grants.
const DATA_PORT: u64 = EXTRAS;
const CONTROL_PORT: u64 = EXTRAS + 1;
const INTERRUPT: u64 = EXTRAS + 2;
const MEMORY: u64 = EXTRAS + 3;

const DATA: u16 = 0x60;
/// Reads the status and writes commands.
const CONTROL: u16 = 0x64;

const STATUS_HAS_DATA: u8 = 1 << 0;
const STATUS_BUSY: u8 = 1 << 1;
const STATUS_FROM_MOUSE: u8 = 1 << 5;

const READ_SETTINGS: u8 = 0x20;
const WRITE_SETTINGS: u8 = 0x60;
const TURN_OFF_MOUSE: u8 = 0xa7;
const TURN_ON_KEYBOARD: u8 = 0xae;

const KEYBOARD_INTERRUPTS: u8 = 1 << 0;
const MOUSE_INTERRUPTS: u8 = 1 << 1;
const KEYBOARD_OFF: u8 = 1 << 4;
/// Turns what modern keyboards send into the codes [`decode`] knows.
const TRANSLATE: u8 = 1 << 6;

/// A command for the keyboard itself.
const START_SCANNING: u8 = 0xf4;

struct Keyboard {
    interrupts: Notification,
    decoder: Decoder,
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run() -> Result<(), Error> {
    let mut keyboard = Keyboard::set_up()?;
    service::ready()?;
    let mut next = CALLS.recv()?;
    loop {
        let Message {
            label,
            words: [limit, ..],
        } = next.message;
        let (label, key) = match label {
            READ => match keyboard.read(limit.min(MAX_WAIT))? {
                Some(Key(key)) => (OK, key),
                None => (NOTHING, 0),
            },
            _ => (REFUSED, 0),
        };
        next = CALLS.reply_recv(Message {
            label,
            words: [key, 0, 0, 0],
        })?;
    }
}

impl Keyboard {
    fn set_up() -> Result<Self, Error> {
        command(TURN_OFF_MOUSE)?;
        // Whatever is left from before.
        while take_byte()?.is_some() {}
        command(READ_SETTINGS)?;
        let settings = wait_for(take_byte)?;
        let settings = settings & !(MOUSE_INTERRUPTS | KEYBOARD_OFF);
        command(WRITE_SETTINGS)?;
        send(settings | KEYBOARD_INTERRUPTS | TRANSLATE)?;
        command(TURN_ON_KEYBOARD)?;
        send(START_SCANNING)?;

        let notification = make(MEMORY, kind::NOTIFICATION)?;
        bind(INTERRUPT, copy(notification, rights::SEND, 1)?)?;
        Ok(Self {
            interrupts: Notification(notification),
            decoder: Decoder::default(),
        })
    }

    /// Waits up to a number of milliseconds for a key.
    fn read(&mut self, limit: u64) -> Result<Option<Key>, Error> {
        let end = clock() + limit;
        loop {
            while let Some(byte) = take_byte()? {
                if let Some(key) = self.decoder.decode(byte) {
                    return Ok(Some(key));
                }
            }
            let left = end.saturating_sub(clock()) as u32;
            let Some(left) = NonZeroU32::new(left) else {
                return Ok(None);
            };
            match self.interrupts.wait_for(left) {
                // An interrupt that comes before this isn't lost. The controller
                // delivers it now.
                Ok(_) => acknowledge(INTERRUPT)?,
                Err(Error::TimedOut) => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// The next byte from the keyboard or the controller, if there is one.
fn take_byte() -> Result<Option<u8>, Error> {
    loop {
        let status = port_read(CONTROL_PORT, CONTROL)?;
        if status & STATUS_HAS_DATA == 0 {
            return Ok(None);
        }
        let byte = port_read(DATA_PORT, DATA)?;
        if status & STATUS_FROM_MOUSE == 0 {
            return Ok(Some(byte));
        }
    }
}

fn command(command: u8) -> Result<(), Error> {
    wait_until_free()?;
    port_write(CONTROL_PORT, CONTROL, command)
}

fn send(byte: u8) -> Result<(), Error> {
    wait_until_free()?;
    port_write(DATA_PORT, DATA, byte)
}

fn wait_until_free() -> Result<(), Error> {
    wait_for(|| {
        let status = port_read(CONTROL_PORT, CONTROL)?;
        Ok((status & STATUS_BUSY == 0).then_some(()))
    })
}

/// Tries something until it returns a value. Gives up if there seems to be no
/// controller.
fn wait_for<T>(mut f: impl FnMut() -> Result<Option<T>, Error>) -> Result<T, Error> {
    for _ in 0..50 {
        if let Some(value) = f()? {
            return Ok(value);
        }
        sleep(1);
    }
    Err(Error::NoDevice)
}
