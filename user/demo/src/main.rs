//! A client of the other services. The argument picks what it does.

#![no_std]
#![no_main]

mod files;
mod memory;
mod network;
mod sound;

use abi::{Error, kind};
use core::num::NonZeroU32;
use rt::{
    Endpoint, Log, Message, clock,
    display::{Display, Rectangle},
    greeter,
    keyboard::{Key, Keyboard},
    names::{LookupError, look_up},
    object::make,
    service::EXTRAS,
    text,
};

rt::entry!(main);

/// What init's service list grants.
const LOG: Log = Log(EXTRAS);
const SPACE: u64 = EXTRAS + 1;
const MEMORY: u64 = EXTRAS + 2;

fn main(what: usize) -> u64 {
    let result = match what {
        0 => use_services(),
        1 => crash_a_service(),
        3 => use_blood(),
        4 => find_no_greeter(),
        5 => outlast_a_hang(),
        6 => type_and_draw(),
        7 => files::use_everything(),
        8 => files::only_read_settings(),
        9 => files::use_disk(),
        10 => files::crash_disk(),
        11 => files::read_damaged(),
        12 => network::use_everything(),
        13 => network::use_one_host(),
        14 => network::crash_driver(),
        15 => network::ping_router(),
        16 => files::read_version(),
        // 480 and 960 waves in a second.
        17 => sound::play(0, 100),
        18 => sound::play_after_rest(1, 50),
        19 => sound::find_no_card(),
        20 => sound::is_not_allowed(),
        21 => files::write_until_the_end(),
        22 => memory::use_everything(),
        23 => stay_busy(),
        24 => wait_for_a_slow_one(),
        _ => None,
    };
    result.is_none().into()
}

/// Uses all the CPU time it gets for a while.
fn stay_busy() -> Option<()> {
    let end = clock() + 9000;
    while clock() < end {
        for _ in 0..100_000 {
            core::hint::spin_loop();
        }
    }
    Some(())
}

fn add(adder: Endpoint, a: u64, b: u64) -> Result<u64, Error> {
    let request = Message {
        words: [a, b, 0, 0],
        ..Message::default()
    };
    adder.call(request).map(|reply| reply.words[0])
}

fn use_services() -> Option<()> {
    let adder = look_up("adder").ok()?;
    let sum = add(adder, 2, 3).ok()?;
    LOG.line(format_args!("demo: 2 + 3 = {sum}, says the adder"))
        .ok()?;

    // "display" is this program's own name for the serial driver.
    let display = look_up("display").ok()?;
    text::write(display, b"hello from the serial driver\r\n").ok()?;
    let frame = make(MEMORY, kind::FRAME).ok()?;
    let line = b"this line came through shared memory, because it is too long for registers\r\n";
    text::write_long(display, SPACE, frame, line).ok()?;

    // This one exists, but the service list doesn't grant it.
    let hidden = look_up("serial").map(|e| e.0);
    LOG.line(format_args!("demo: looking up serial: {hidden:?}"))
        .ok()?;
    let imaginary = look_up("nonsense").map(|e| e.0);
    (hidden == imaginary && hidden == Err(LookupError::NotFound)).then_some(())
}

fn crash_a_service() -> Option<()> {
    let adder = look_up("adder").ok()?;
    for round in 0..2 {
        let crash = Message {
            label: 666,
            ..Message::default()
        };
        let error = adder.call(crash).err()?;
        LOG.line(format_args!("demo: the adder crashed: {error:?}"))
            .ok()?;
        // The same capability reaches the new copy.
        let sum = add(adder, 40, round).ok()?;
        LOG.line(format_args!("demo: and it's back: 40 + {round} = {sum}"))
            .ok()?;
    }
    Some(())
}

/// "adder" is a service that passes requests on to the real adder, which hangs.
fn outlast_a_hang() -> Option<()> {
    let adder = look_up("adder").ok()?;
    let hang = Message {
        label: 667,
        ..Message::default()
    };
    let start = clock();
    let result = adder.call_for(hang, NonZeroU32::new(200)?);
    if result != Err(Error::TimedOut) || clock() - start < 200 {
        return None;
    }
    LOG.line(format_args!("demo: gave up on the adder")).ok()?;
    // Without a time limit, this waits until init has replaced the real adder.
    // The one in the middle must survive that, so this isn't an error.
    let sum = add(adder, 40, 2).ok()?;
    LOG.line(format_args!("demo: it's back: 40 + 2 = {sum}"))
        .ok()?;
    (sum == 42).then_some(())
}

/// "adder" may take longer than most services, because it uses a slow one. Then it hangs.
fn wait_for_a_slow_one() -> Option<()> {
    let adder = look_up("adder").ok()?;
    let slow = Message {
        label: 668,
        words: [7000, 0, 0, 0],
    };
    adder.call(slow).ok()?;
    LOG.line(format_args!("demo: the adder was slow")).ok()?;
    outlast_a_hang()
}

/// Shows what is typed, until escape. Then it draws something, and ends with the
/// next key.
fn type_and_draw() -> Option<()> {
    let display = Display(look_up("display").ok()?);
    let keyboard = Keyboard(look_up("keyboard").ok()?);
    display.print("Type something. Escape ends it.\n").ok()?;
    LOG.line(format_args!("demo: ready to type")).ok()?;
    loop {
        let key = keyboard.read().ok()?;
        let result = match key {
            Key::ESCAPE => break,
            Key::ENTER => display.print("\n"),
            Key::BACKSPACE => display.print("\x08 \x08"),
            Key::UP => display.print("<up>"),
            Key::DOWN => display.print("<down>"),
            Key::LEFT => display.print("<left>"),
            Key::RIGHT => display.print("<right>"),
            _ => match key.character() {
                Some(c) => text::write(display.0, &[c]),
                None => display.print("<?>"),
            },
        };
        result.ok()?;
    }

    // Enough lines to scroll away what was typed.
    let (width, height) = display.size().ok()?;
    for line in 0..height / 16 {
        let digits = [b'0' + (line / 10) as u8, b'0' + (line % 10) as u8];
        display.print("\nline ").ok()?;
        text::write(display.0, &digits).ok()?;
    }
    let area = |left| Rectangle {
        left,
        top: 0,
        width: 100,
        height: 50,
    };
    display.fill(area(width / 2), 0x20_c0_40).ok()?;
    // Most of this one is off the screen.
    display.fill(area(width - 10), 0xff_00_00).ok()?;
    display.move_cursor(width / 16, 1).ok()?;
    display.print("on top").ok()?;
    LOG.line(format_args!("demo: drawn")).ok()?;
    keyboard.read().ok()?;
    display.clear().ok()?;
    display.print("bye").ok()
}

/// Calls the service that is written in Blood.
fn use_blood() -> Option<()> {
    let greeter = look_up("greeter").ok()?;
    let call = |label, first| {
        let request = Message {
            label,
            words: [first, 0, 0, 0],
        };
        greeter.call(request)
    };
    let greet = |name: &str| {
        let mut bytes = [0; 32];
        bytes[..name.len()].copy_from_slice(name.as_bytes());
        let mut request = Message {
            label: greeter::GREET | (name.len() as u64) << 32,
            ..Message::default()
        };
        for (word, bytes) in request.words.iter_mut().zip(bytes.as_chunks().0) {
            *word = u64::from_le_bytes(*bytes);
        }
        greeter.call(request)
    };
    let answer = |label, first| Message {
        label,
        words: [first, 0, 0, 0],
    };

    let first = greet("demo").ok()?;
    let second = greet("demo").ok()?;
    // This would clear the terminal.
    let rude = greet("\x1b[2J").ok()?;
    let nameless = greet("").ok()?;
    let refused = answer(greeter::REFUSED, 0);
    let expected = [
        (first, answer(greeter::OK, 1)),
        (second, answer(greeter::OK, 2)),
        (rude, refused),
        (nameless, refused),
    ];
    if expected.iter().any(|(got, expected)| got != expected) {
        return None;
    }
    LOG.line(format_args!("demo: greeted twice, refused twice"))
        .ok()?;

    // Over and over, so that it runs out of memory if it keeps any.
    for _ in 0..50 {
        let sum = call(greeter::SUM, greeter::MAX_SUM).ok()?;
        if sum != answer(greeter::OK, 50_005_000) {
            return None;
        }
    }
    LOG.line(format_args!("demo: Blood adds up")).ok()?;

    let crash = call(greeter::CRASH, 7).err()?;
    LOG.line(format_args!("demo: Blood crashed: {crash:?}"))
        .ok()?;
    // A new copy starts counting again.
    if greet("demo again").ok()? != answer(greeter::OK, 1) {
        return None;
    }
    LOG.line(format_args!("demo: and it's back")).ok()
}

/// The greeter runs, but this program isn't allowed to use it.
fn find_no_greeter() -> Option<()> {
    let result = look_up("greeter").map(|e| e.0);
    LOG.line(format_args!("demo: looking up greeter: {result:?}"))
        .ok()?;
    (result == Err(LookupError::NotFound)).then_some(())
}
