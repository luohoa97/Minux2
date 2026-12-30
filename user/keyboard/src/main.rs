//! The driver for a PS/2 keyboard and mouse. The argument picks what it does:
//!
//! - 0: it waits for programs that ask for keys, and leaves the mouse alone.
//! - 1: it tells the compositor about everything that happens.

#![no_std]
#![no_main]

mod absolute;
mod decode;

use abi::{Error, kind, rights};
use absolute::Moved;
use core::{mem::take, num::NonZeroU32};
use decode::{Decoder, Held, Packets};
use rt::{
    Endpoint, Event, Message, Notification, clock,
    compositor::{BUTTON, INPUT, KEY, MOTION, POSITION, WHEEL},
    keyboard::{Key, LISTEN, MAX_WAIT, NOTHING, OK, READ, REFUSED},
    layout::{self, Modifiers},
    names::look_up,
    object::{acknowledge, bind, copy, delete, make, port_read, port_write},
    reply,
    service::{self, CALLS, EXTRAS},
    sleep,
};
use wayland::protocol::button;

rt::entry!(main);

/// What init's service list grants.
const DATA_PORT: u64 = EXTRAS;
const CONTROL_PORT: u64 = EXTRAS + 1;
const INTERRUPT: u64 = EXTRAS + 2;
const MEMORY: u64 = EXTRAS + 3;
/// Only together with a compositor.
const MOUSE_INTERRUPT: u64 = EXTRAS + 4;
const HYPERVISOR_PORTS: u64 = EXTRAS + 5;

/// Bits of the notification.
const KEYBOARD_BIT: u64 = 1;
const MOUSE_BIT: u64 = 2;

const DATA: u16 = 0x60;
/// Reads the status and writes commands.
const CONTROL: u16 = 0x64;

const STATUS_HAS_DATA: u8 = 1 << 0;
const STATUS_BUSY: u8 = 1 << 1;
const STATUS_FROM_MOUSE: u8 = 1 << 5;

const READ_SETTINGS: u8 = 0x20;
const WRITE_SETTINGS: u8 = 0x60;
const TURN_OFF_MOUSE: u8 = 0xa7;
const TURN_ON_MOUSE: u8 = 0xa8;
/// The next byte goes to the mouse.
const TO_MOUSE: u8 = 0xd4;
const TURN_ON_KEYBOARD: u8 = 0xae;

const KEYBOARD_INTERRUPTS: u8 = 1 << 0;
const MOUSE_INTERRUPTS: u8 = 1 << 1;
const KEYBOARD_OFF: u8 = 1 << 4;
const MOUSE_OFF: u8 = 1 << 5;
/// Turns what modern keyboards send into the codes [`decode`] knows.
const TRANSLATE: u8 = 1 << 6;

/// A command for the keyboard or the mouse itself, which makes it report what
/// happens.
const START: u8 = 0xf4;
/// Its answer.
const DONE: u8 = 0xfa;
/// The mouse takes the next byte as how often it should report each second.
const SET_RATE: u8 = 0xf3;
/// These rates in a row ask a mouse to report its wheel too, if it has one.
const WHEEL_PLEASE: [u8; 3] = [200, 100, 80];
const USUAL_RATE: u8 = 100;
const GET_KIND: u8 = 0xf2;
/// What a mouse is that reports its wheel.
const WITH_WHEEL: u8 = 3;

struct Keyboard {
    interrupts: Notification,
    decoder: Decoder,
    modifiers: Modifiers,
    /// Keys that wait, oldest first.
    keys: [Key; MAX_KEYS],
    count: usize,
}

const MAX_KEYS: usize = 64;

/// Where a byte came from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Keyboard,
    Mouse,
}

fn main(argument: usize) -> u64 {
    let result = match argument {
        0 => answer_programs(),
        _ => tell_compositor(),
    };
    match result {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn answer_programs() -> Result<(), Error> {
    let mut keyboard = Keyboard::set_up()?;
    let mut listener = None;
    service::ready()?;
    loop {
        let old = keyboard.count;
        keyboard.collect()?;
        if keyboard.count > old {
            tell_listener(&mut listener);
        }
        let request = match CALLS.recv_or_wait(true, keyboard.interrupts, None)? {
            Event::Call(request) => request,
            // An interrupt that comes before this isn't lost. The controller
            // delivers it now.
            Event::Bits(_) => {
                acknowledge(INTERRUPT)?;
                continue;
            }
        };
        let [limit, ..] = request.message.words;
        let (label, key) = match (request.message.label, request.capability) {
            (READ, None) => match keyboard.read(limit.min(MAX_WAIT))? {
                Some(Key(key)) => (OK, key),
                None => (NOTHING, 0),
            },
            (LISTEN, Some(handle)) => {
                if let Some(Notification(old)) = listener.replace(Notification(handle)) {
                    delete(old)?;
                }
                if keyboard.count > 0 {
                    tell_listener(&mut listener);
                }
                (OK, 0)
            }
            (_, capability) => {
                if let Some(handle) = capability {
                    delete(handle)?;
                }
                (REFUSED, 0)
            }
        };
        let answer = Message {
            label,
            words: [key, 0, 0, 0],
        };
        match reply(answer) {
            // The program ended meanwhile.
            Ok(()) | Err(Error::NoCaller) => {}
            Err(error) => return Err(error),
        }
    }
}

fn tell_listener(listener: &mut Option<Notification>) {
    if let Some(notification) = *listener
        && notification.notify().is_err()
    {
        // Nobody has it any more.
        let _ = delete(notification.0);
        *listener = None;
    }
}

fn tell_compositor() -> Result<(), Error> {
    let compositor = look_up("compositor").map_err(|_| Error::BadArgument)?;
    let (interrupts, wheel) = set_up(true)?;
    let mut absolute = absolute::Mouse::set_up(HYPERVISOR_PORTS)?;
    service::ready()?;
    let (mut decoder, mut packets) = (Decoder::default(), Packets::new(wheel));
    let mut buttons = 0;
    let mut held = Held::default();
    // How far the PS/2 mouse moved, to the right and down.
    let mut moved = (0, 0);
    loop {
        while let Some((from, byte)) = take_byte()? {
            if from == Source::Keyboard {
                if let Some((number, down)) = decoder.decode(byte)
                    && held.change(number, down)
                {
                    tell(compositor, KEY, [number.into(), down.into()]);
                }
            } else if let Some(movement) = packets.decode(byte) {
                moved.0 += movement.right;
                moved.1 += movement.down;
                if absolute.is_none() {
                    tell_movement(compositor, take(&mut moved));
                    tell_buttons(compositor, movement.buttons, &mut buttons);
                    tell_wheel(compositor, movement.wheel);
                }
            }
        }
        if let Some(mouse) = &mut absolute {
            while let Some(event) = mouse.next()? {
                match event.moved {
                    Some(Moved::To(x, y)) => {
                        tell(compositor, POSITION, [x.into(), y.into()]);
                    }
                    Some(Moved::By(right, down)) => tell_movement(compositor, (right, down)),
                    None => {}
                }
                tell_buttons(compositor, event.buttons, &mut buttons);
                tell_wheel(compositor, event.wheel);
            }
            // The buttons can come from the absolute mouse while the movement comes from here.
            tell_movement(compositor, mouse.without_news(take(&mut moved)));
        }
        let bits = interrupts.wait()?;
        for (bit, interrupt) in [(KEYBOARD_BIT, INTERRUPT), (MOUSE_BIT, MOUSE_INTERRUPT)] {
            if bits & bit != 0 {
                acknowledge(interrupt)?;
            }
        }
    }
}

fn tell_movement(compositor: Endpoint, (right, down): (i32, i32)) {
    if (right, down) != (0, 0) {
        tell(compositor, MOTION, [word(right), word(down)]);
    }
}

/// Says which buttons changed.
fn tell_buttons(compositor: Endpoint, now: u8, buttons: &mut u8) {
    let changed = *buttons ^ now;
    *buttons = now;
    for (bit, number) in [
        (1 << 0, button::LEFT),
        (1 << 1, button::RIGHT),
        (1 << 2, button::MIDDLE),
    ] {
        if changed & bit != 0 {
            let down = now & bit != 0;
            tell(compositor, BUTTON, [number.into(), down.into()]);
        }
    }
}

fn tell_wheel(compositor: Endpoint, clicks: i32) {
    if clicks != 0 {
        tell(compositor, WHEEL, [word(clicks), 0]);
    }
}

fn word(number: i32) -> u64 {
    i64::from(number).cast_unsigned()
}

fn tell(compositor: Endpoint, what: u64, [a, b]: [u64; 2]) {
    let event = Message {
        label: INPUT,
        words: [what, a, b, 0],
    };
    // While the compositor restarts, there is nobody to tell.
    let _ = compositor.call(event);
}

/// Turns on the keyboard, and the mouse if it's wanted and there is one. Returns
/// what the interrupts notify, and whether the mouse reports a wheel.
fn set_up(mouse: bool) -> Result<(Notification, bool), Error> {
    command(TURN_OFF_MOUSE)?;
    // Whatever is left from before.
    while take_byte()?.is_some() {}
    command(READ_SETTINGS)?;
    let (_, settings) = wait_for(take_byte)?;
    let mut settings = settings & !(MOUSE_INTERRUPTS | KEYBOARD_OFF);
    settings |= KEYBOARD_INTERRUPTS | TRANSLATE;
    if mouse {
        command(TURN_ON_MOUSE)?;
        settings = settings & !MOUSE_OFF | MOUSE_INTERRUPTS;
    }
    command(WRITE_SETTINGS)?;
    send(settings)?;

    let notification = make(MEMORY, kind::NOTIFICATION)?;
    bind(INTERRUPT, copy(notification, rights::SEND, KEYBOARD_BIT)?)?;
    let mut wheel = false;
    if mouse {
        bind(
            MOUSE_INTERRUPT,
            copy(notification, rights::SEND, MOUSE_BIT)?,
        )?;
        match start_mouse() {
            Ok(has_wheel) => wheel = has_wheel,
            // The keyboard also works alone.
            Err(Error::NoDevice) => {}
            Err(error) => return Err(error),
        }
    }
    command(TURN_ON_KEYBOARD)?;
    send(START)?;
    Ok((Notification(notification), wheel))
}

/// Returns whether it reports a wheel.
fn start_mouse() -> Result<bool, Error> {
    for rate in WHEEL_PLEASE {
        tell_mouse(SET_RATE)?;
        tell_mouse(rate)?;
    }
    tell_mouse(GET_KIND)?;
    let (_, kind) = wait_for(|| Ok(take_byte()?.filter(|(from, _)| *from == Source::Mouse)))?;
    tell_mouse(SET_RATE)?;
    tell_mouse(USUAL_RATE)?;
    tell_mouse(START)?;
    Ok(kind == WITH_WHEEL)
}

fn tell_mouse(byte: u8) -> Result<(), Error> {
    command(TO_MOUSE)?;
    send(byte)?;
    wait_for(|| Ok(take_byte()?.filter(|byte| *byte == (Source::Mouse, DONE)))).map(|_| ())
}

impl Keyboard {
    fn set_up() -> Result<Self, Error> {
        Ok(Self {
            interrupts: set_up(false)?.0,
            decoder: Decoder::default(),
            modifiers: Modifiers::default(),
            keys: [Key(0); MAX_KEYS],
            count: 0,
        })
    }

    /// Turns everything that the hardware has into keys. They get lost if there are
    /// too many.
    fn collect(&mut self) -> Result<(), Error> {
        while let Some((from, byte)) = take_byte()? {
            if from == Source::Keyboard
                && let Some((number, down)) = self.decoder.decode(byte)
            {
                self.modifiers.update(number, down);
                let key = layout::key(number, self.modifiers.bits());
                if let Some(key) = key.filter(|_| down)
                    && let Some(free) = self.keys.get_mut(self.count)
                {
                    *free = key;
                    self.count += 1;
                }
            }
        }
        Ok(())
    }

    /// Waits up to a number of milliseconds for a key.
    fn read(&mut self, limit: u64) -> Result<Option<Key>, Error> {
        let end = clock() + limit;
        loop {
            self.collect()?;
            if self.count > 0 {
                let first = self.keys[0];
                self.keys.copy_within(1..self.count, 0);
                self.count -= 1;
                return Ok(Some(first));
            }
            let left = end.saturating_sub(clock()) as u32;
            let Some(left) = NonZeroU32::new(left) else {
                return Ok(None);
            };
            match self.interrupts.wait_for(left) {
                Ok(_) => acknowledge(INTERRUPT)?,
                Err(Error::TimedOut) => {}
                Err(error) => return Err(error),
            }
        }
    }
}

/// The next byte from a device or the controller, if there is one. What the
/// controller says counts as from the keyboard.
fn take_byte() -> Result<Option<(Source, u8)>, Error> {
    let status = port_read(CONTROL_PORT, CONTROL)?;
    if status & STATUS_HAS_DATA == 0 {
        return Ok(None);
    }
    let from = match status & STATUS_FROM_MOUSE {
        0 => Source::Keyboard,
        _ => Source::Mouse,
    };
    Ok(Some((from, port_read(DATA_PORT, DATA)?)))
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
