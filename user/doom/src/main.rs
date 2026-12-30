//! Doom, in a window. The game itself is C code in `source/`, unchanged. This
//! gives it a screen, a keyboard and a clock.
//!
//! `doom.needs` says what it gets from the shell. That includes the directory
//! with the levels, pictures and so on, and one for saved games.

#![no_std]
#![no_main]

mod sound;

use abi::Error;
use core::{
    cell::UnsafeCell,
    ffi::{CStr, c_char, c_int},
    slice,
};
use rt::{
    Endpoint, clock, layout,
    shell::{COMPOSITOR, MEMORY, SPACE},
    sleep,
    start::{self, capability},
};
use window::{Input, Window};

rt::entry!(main);

/// Of the picture. `doomgeneric.h` says the same.
const WIDTH: u32 = 640;
const HEIGHT: u32 = 400;

/// How much memory Doom manages itself, in megabytes, is one of them. More can follow.
const ARGUMENTS: [&CStr; 5] = [c"doom", c"-mb", c"16", c"-nogui", c"-iwad"];
/// The levels, pictures and sounds, in the `.hatpak` and in the system.
const OWN_DATA: &CStr = c"/app/share/doom/freedoom1.wad";
const DATA: &CStr = c"/usr/share/doom/freedoom1.wad";

const MAX_ARGUMENTS: usize = 32;

/// How much text to keep for when something goes wrong.
const MAX_TEXT: usize = 600;

/// How often the window shows new text, in milliseconds. Doom prints some of it one
/// character at a time, and a compositor can take a whole frame for each.
const TEXT_EVERY: u64 = 50;

/// How far Doom turns, in its own unit, when the mouse goes from one side of the picture
/// to the other. That's all the way around.
const WHOLE_TURN: i32 = 8192;
/// The mouse can't go past the edge of the screen. In this part of the picture at each
/// side, Doom goes on turning instead: one of so many parts.
const SIDE: i32 = 12;
/// How long a whole turn takes there, in milliseconds. It's slower further inside.
const SIDE_TURN: i32 = 1500;

unsafe extern "C" {
    fn minux_start(count: c_int, arguments: *const *const c_char, quit: extern "C" fn());
    fn minux_wants_input() -> c_int;
    fn minux_mouse(down: c_int, right: c_int);
    fn doomgeneric_Tick();
    fn chdir(path: *const c_char) -> c_int;
    fn atexit(function: extern "C" fn()) -> c_int;
    static DG_ScreenBuffer: *const u32;
}

struct Game {
    window: Window,
    /// Whether the window shows the game, and not text.
    playing: bool,
    /// Whether Doom just heard of a key that went down.
    pressed: bool,
    button: bool,
    mouse: Mouse,
    /// When the window last showed new text.
    shown: u64,
    /// The last text that Doom printed.
    text: [u8; MAX_TEXT],
    length: usize,
}

/// Turns places of the mouse into turns of the player.
#[derive(Default)]
struct Mouse {
    /// Whether it moved since it came. Someone who only uses the keyboard may have left
    /// it at the side.
    moved: bool,
    time: u64,
}

impl Mouse {
    /// `place` is how far it is from the left, and the width of the picture. `distance` is
    /// how far it moved to the right since the last call. Returns how far to turn right.
    fn turn(&mut self, place: Option<(i32, i32)>, distance: i32, now: u64) -> i32 {
        let passed = (now - core::mem::replace(&mut self.time, now)).min(100) as i32;
        let Some((x, width)) = place else {
            *self = Self {
                time: now,
                ..Self::default()
            };
            return 0;
        };
        self.moved |= distance != 0;
        let side = width / SIDE;
        // Negative on the left.
        let depth = (x - side).min(0) + (x + 1 - (width - side)).max(0);
        let mut turn = distance * WHOLE_TURN / width;
        // Not on the way back.
        if self.moved && side > 0 && distance * depth >= 0 {
            turn += WHOLE_TURN * passed / SIDE_TURN * depth / side;
        }
        turn
    }
}

/// Doom's code calls back without saying for whom, so there is one for all.
struct Shared(UnsafeCell<Option<Game>>);

// SAFETY: there is only one thread.
unsafe impl Sync for Shared {}

static GAME: Shared = Shared(UnsafeCell::new(None));

/// Runs `f` on the game. If the window is gone, so is the program.
fn game<R>(f: impl FnOnce(&mut Game) -> Result<R, Error>) -> R {
    // SAFETY: there is one thread, and nothing that `f` does here calls this or
    // Doom.
    let game = unsafe { &mut *GAME.0.get() }.as_mut();
    match game.ok_or(Error::Disconnected).and_then(f) {
        Ok(result) => result,
        Err(error) => rt::exit(error as u64),
    }
}

fn main(_: usize) -> u64 {
    match start() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn start() -> Result<(), Error> {
    let compositor = Endpoint(capability(COMPOSITOR)?);
    let (space, memory) = (capability(SPACE)?, capability(MEMORY)?);
    // SAFETY: this is the only one.
    let mut window = unsafe { Window::open(compositor, space, memory, "Doom", (WIDTH, HEIGHT)) }?;
    window.allow_resize()?;
    let new = Game {
        window,
        playing: false,
        pressed: false,
        button: false,
        mouse: Mouse::default(),
        shown: 0,
        text: [0; MAX_TEXT],
        length: 0,
    };
    // SAFETY: nothing uses it yet.
    unsafe { *GAME.0.get() = Some(new) };
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(space, memory, print) }?;
    // Doom keeps saved games and settings where it starts. A `.hatpak` has a directory for
    // that as its home.
    let is_hatpak = capability("/app").is_ok();
    let mut own = start::page().capabilities().map(|(name, _)| name);
    let own = match is_hatpak {
        true => start::variable("HOME"),
        false => own.find(|name| name.ends_with("/.doom")),
    };
    if let Some(own) = own {
        let mut path = [0; 256];
        let place = path.get_mut(..own.len()).filter(|_| own.len() < 256);
        place.ok_or(Error::TooLong)?.copy_from_slice(own.as_bytes());
        // Without it, they are gone when Doom ends. SAFETY: it's a C string.
        unsafe { chdir(path.as_ptr().cast()) };
    }

    // The one after the last must stay null.
    let mut arguments = [core::ptr::null(); MAX_ARGUMENTS + 1];
    let mut count = 0;
    let given = start::page().arguments().skip(1);
    let data = if is_hatpak { OWN_DATA } else { DATA };
    let first = ARGUMENTS.into_iter().chain([data]);
    for argument in first.chain(given).take(MAX_ARGUMENTS) {
        arguments[count] = argument.as_ptr();
        count += 1;
    }
    // SAFETY: the arguments stay until this function returns, which it never does,
    // and Doom doesn't change them.
    unsafe {
        atexit(failed);
        minux_start(count as c_int, arguments.as_ptr(), quit);
        loop {
            doomgeneric_Tick();
        }
    }
}

/// The player chose to quit. Doom has cleaned up already.
extern "C" fn quit() {
    game(|game| game.window.close());
    rt::exit(0);
}

/// Doom called `exit`, which it only does when it can't go on. Shows why, until
/// someone presses a key.
extern "C" fn failed() {
    game(|game| {
        let console = game.window.console();
        console.clear();
        console.print(&game.text[..game.length]);
        console.print(b"\nPress a key to close this.\n");
        // The keys from before don't count.
        while game.window.next_input()?.is_some() {}
        loop {
            if let Some(Input::Key(_, true) | Input::Close) = game.window.next_input()? {
                return game.window.close();
            }
            sleep(20);
        }
    });
    rt::exit(1);
}

/// Doom says a lot while it starts, which takes a moment. The window shows it.
fn print(text: &[u8]) {
    game(|game| {
        for byte in text {
            if game.length == MAX_TEXT {
                game.text.copy_within(MAX_TEXT / 2.., 0);
                game.length = MAX_TEXT / 2;
            }
            game.text[game.length] = *byte;
            game.length += 1;
        }
        if game.playing {
            return Ok(());
        }
        game.window.console().print(text);
        let now = clock();
        if now < game.shown + TEXT_EVERY {
            return Ok(());
        }
        game.window.present()?;
        game.shown = clock();
        Ok(())
    });
}

#[unsafe(no_mangle)]
extern "C" fn DG_DrawFrame() {
    // SAFETY: `glue.c` has a picture of this size there, and Doom doesn't draw
    // while this runs.
    let picture = unsafe { slice::from_raw_parts(DG_ScreenBuffer, (WIDTH * HEIGHT) as usize) };
    game(|game| {
        game.playing = true;
        game.window.show_picture(picture)
    });
}

#[unsafe(no_mangle)]
extern "C" fn DG_SleepMs(milliseconds: u32) {
    sleep(milliseconds.into());
}

#[unsafe(no_mangle)]
extern "C" fn DG_GetTicksMs() -> u32 {
    clock() as u32
}

/// The window's title says it already.
#[unsafe(no_mangle)]
extern "C" fn DG_SetWindowTitle(_title: *const c_char) {}

/// # Safety
/// Both must be valid for writes.
#[unsafe(no_mangle)]
unsafe extern "C" fn DG_GetKey(pressed: *mut c_int, key: *mut u8) -> c_int {
    // SAFETY: there is one thread.
    if unsafe { minux_wants_input() } == 0 {
        // It all waits, and so does how far the mouse moved.
        return 0;
    }
    let Some((code, down)) = next_key() else {
        tell_mouse();
        return 0;
    };
    if !down {
        // Doom doesn't ask again in this step.
        tell_mouse();
    }
    // SAFETY: the caller guarantees it.
    unsafe {
        pressed.write(down.into());
        key.write(code);
    }
    1
}

/// Tells Doom about the mouse. This must run once in each step, at its end, because Doom only
/// looks at the last movement.
fn tell_mouse() {
    let (button, turn) = game(|game| {
        let place = game.window.pointer();
        let distance = game.window.take_moved();
        Ok((game.button, game.mouse.turn(place, distance, clock())))
    });
    // SAFETY: Doom is ready for events when it asks for keys.
    unsafe { minux_mouse(button.into(), turn) };
}

/// Doom asks until there are no more or a key went up, and then moves the game on by one
/// step. Returns Doom's own number for a key, and whether it's down.
fn next_key() -> Option<(u8, bool)> {
    game(|game| {
        // If this also went up by then, it would do nothing.
        if core::mem::take(&mut game.pressed) {
            return Ok(None);
        }
        loop {
            match game.window.next_input()? {
                None => return Ok(None),
                Some(Input::Button(down)) => {
                    game.button = down;
                    // This is part of what the step ends with.
                    return Ok(None);
                }
                Some(Input::Close) => {
                    game.window.close()?;
                    rt::exit(0);
                }
                Some(Input::Key(number, down)) => {
                    if let Some(key) = doom_key(number) {
                        game.pressed = down;
                        return Ok(Some((key, down)));
                    }
                }
            }
        }
    })
}

/// Doom's own number for a key, from `doomkeys.h`.
fn doom_key(number: u8) -> Option<u8> {
    const USE: u8 = 0xa2;
    const FIRE: u8 = 0xa3;
    const RUN: u8 = 0x80 + 0x36;
    const STRAFE: u8 = 0x80 + 0x38;
    Some(match number {
        1 => 27,
        14 => 0x7f,
        15 => b'\t',
        28 | 96 => 13,
        29 | 97 => FIRE,
        42 | 54 => RUN,
        56 | 100 => STRAFE,
        57 => USE,
        // F1 to F10, and then F11 and F12.
        59..=68 | 87 | 88 => 0x80 + number,
        103 => 0xad,
        105 => 0xac,
        106 => 0xae,
        108 => 0xaf,
        119 => 0xff,
        _ => {
            let key = layout::key(number, 0)?;
            return key.character().filter(u8::is_ascii);
        }
    })
}
