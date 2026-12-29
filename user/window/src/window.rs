//! A window with a console in it.

use crate::{
    connection::{Connection, EVENTS},
    frame::{Buffers, Part, buffer_bytes, outer_size},
};
use abi::Error;
use core::num::NonZeroU32;
use rt::{
    Endpoint, clock,
    console::{Cells, Console, NO_CELLS},
    keyboard::Key,
    layout, shell,
    start::capability,
};
use wayland::{
    protocol::{
        DISPLAY, buffer_event, button, callback_event, compositor, display, display_event, format,
        keyboard_event, pointer_event, registry, registry_event, seat, shm, shm_pool, state,
        surface, toplevel, toplevel_event, wm_base, wm_base_event, xdg_surface, xdg_surface_event,
    },
    wire::{HEADER, Header, MAX_MESSAGE, Reader, Writer, from_fixed},
};

// The ids of all objects. A compositor may insist that they come in this order,
// without gaps.
const REGISTRY: u32 = 2;
const SYNC: u32 = 3;
const COMPOSITOR: u32 = 4;
const SHM: u32 = 5;
const SEAT: u32 = 6;
const WM_BASE: u32 = 7;
const KEYBOARD: u32 = 8;
const POINTER: u32 = 9;
const POOL: u32 = 10;
/// The second one has the next number.
const BUFFERS: u32 = 11;
const SURFACE: u32 = 13;
const XDG_SURFACE: u32 = 14;
const TOPLEVEL: u32 = 15;

/// What it needs from the compositor, with the version and the id.
const NEEDS: [(&str, u32, u32); 4] = [
    ("wl_compositor", 4, COMPOSITOR),
    ("wl_shm", 1, SHM),
    ("wl_seat", 5, SEAT),
    ("xdg_wm_base", 1, WM_BASE),
];

const MAX_KEYS: usize = 32;
const MAX_INPUTS: usize = 64;

/// What someone does, for programs that need to know how long a key is down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    /// A key by its Linux number went down or up. There are no repeats.
    Key(u8, bool),
    /// The left mouse button went down inside the frame, or up after that.
    Button(bool),
    /// The window's close button.
    Close,
}

/// A key that is held down.
#[derive(Clone, Copy)]
struct Held {
    number: u8,
    key: Key,
    /// When it counts as pressed again.
    next: u64,
}

pub struct Window {
    connection: Connection,
    console: Console<Buffers>,
    title: &'static str,
    /// The compositor's numbers for [`NEEDS`].
    names: [Option<u32>; NEEDS.len()],
    synced: bool,
    configured: bool,
    /// Whether it has the keyboard.
    active: bool,
    /// Whether to draw the frame again.
    old_frame: bool,
    /// Which buffers the compositor uses.
    busy: [bool; 2],
    pointer: (i32, i32),
    /// Whether the program knows that the mouse button is down.
    button: bool,
    modifiers: u32,
    /// How long until a key repeats, and then how often, in milliseconds.
    repeat: Option<(u64, u64)>,
    held: Option<Held>,
    /// Keys that wait, oldest first.
    keys: [Option<Key>; MAX_KEYS],
    /// The same, once the program asked for [`Input`]s.
    inputs: Option<[Option<Input>; MAX_INPUTS]>,
    /// Which keys are down, as bits.
    down: [u64; 4],
    /// Bits of the notification that aren't for the window.
    other: u64,
}

impl Window {
    /// Opens a window with what the shell gave this program. Returns nothing if
    /// there are no windows.
    ///
    /// # Safety
    /// A program may only ever open one.
    pub unsafe fn from_shell(title: &'static str, size: (u32, u32)) -> Result<Option<Self>, Error> {
        let Ok(compositor) = capability(shell::COMPOSITOR) else {
            return Ok(None);
        };
        let (space, memory) = (capability(shell::SPACE)?, capability(shell::MEMORY)?);
        // SAFETY: the caller promises that there is only one.
        unsafe { Self::open(Endpoint(compositor), space, memory, title, size) }.map(Some)
    }

    /// Opens a window for content of this size in pixels. `space` is the program's
    /// own address space, and `memory` is untyped memory, about 16 frames.
    ///
    /// # Safety
    /// A program may only ever open one.
    pub unsafe fn open(
        compositor: Endpoint,
        space: u64,
        memory: u64,
        title: &'static str,
        size: (u32, u32),
    ) -> Result<Self, Error> {
        // SAFETY: the caller promises that there is only one.
        let mut connection = unsafe { Connection::new(compositor, space, memory) }?;
        let size = outer_size(size);
        let bytes = 2 * buffer_bytes(size);
        let address = connection.share(bytes)?;
        // SAFETY: that much was just mapped there, and it stays.
        let buffers = unsafe { Buffers::new(address, size) };
        static mut CELLS: Cells = NO_CELLS;
        let cells = &raw mut CELLS;
        // SAFETY: only this function uses them, and it only runs once.
        let cells = unsafe { &mut *cells };
        let mut window = Self {
            connection,
            console: Console::new(buffers, cells),
            title,
            names: [None; NEEDS.len()],
            synced: false,
            configured: false,
            active: false,
            old_frame: true,
            busy: [false; 2],
            pointer: (0, 0),
            button: false,
            modifiers: 0,
            repeat: None,
            held: None,
            keys: [None; MAX_KEYS],
            inputs: None,
            down: [0; 4],
            other: 0,
        };
        window.set_up(size, bytes)?;
        Ok(window)
    }

    fn set_up(&mut self, (width, height): (u32, u32), bytes: u64) -> Result<(), Error> {
        self.request(DISPLAY, display::GET_REGISTRY, &[REGISTRY])?;
        self.request(DISPLAY, display::SYNC, &[SYNC])?;
        self.wait_until(|window| window.synced)?;
        for ((text, version, id), name) in NEEDS.into_iter().zip(self.names) {
            let bind = Writer::new(REGISTRY, registry::BIND)
                .uint(name.ok_or(Error::NoDevice)?)
                .string(text)
                .uint(version)
                .uint(id);
            self.connection.send(bind)?;
        }
        self.request(SEAT, seat::GET_KEYBOARD, &[KEYBOARD])?;
        self.request(SEAT, seat::GET_POINTER, &[POINTER])?;
        self.request(SHM, shm::CREATE_POOL, &[POOL, bytes as u32])?;
        for (id, offset) in [(BUFFERS, 0), (BUFFERS + 1, bytes as u32 / 2)] {
            let words = [id, offset, width, height, width * 4, format::XRGB];
            self.request(POOL, shm_pool::CREATE_BUFFER, &words)?;
        }
        self.request(COMPOSITOR, compositor::CREATE_SURFACE, &[SURFACE])?;
        self.request(WM_BASE, wm_base::GET_XDG_SURFACE, &[XDG_SURFACE, SURFACE])?;
        self.request(XDG_SURFACE, xdg_surface::GET_TOPLEVEL, &[TOPLEVEL])?;
        let title = Writer::new(TOPLEVEL, toplevel::SET_TITLE).string(self.title);
        self.connection.send(title)?;
        self.request(SURFACE, surface::COMMIT, &[])?;
        self.wait_until(|window| window.configured)?;
        self.present()
    }

    fn request(&mut self, id: u32, opcode: u16, words: &[u32]) -> Result<(), Error> {
        let request = Writer::new(id, opcode);
        let request = words.iter().fold(request, |r, word| r.uint(*word));
        self.connection.send(request)
    }

    /// Everything works like in [`rt::display`]. What was drawn may only show up in
    /// [`Self::read`].
    pub fn console(&mut self) -> &mut Console<Buffers> {
        &mut self.console
    }

    pub fn notification(&self) -> rt::Notification {
        self.connection.notification()
    }

    /// When a key that is held down counts as pressed again. [`Self::read`] must
    /// run then.
    pub fn next_repeat(&self) -> Option<u64> {
        self.held.map(|held| held.next)
    }

    /// Takes the bits of the notification that aren't for the window.
    pub fn take_other(&mut self) -> u64 {
        core::mem::take(&mut self.other)
    }

    /// Closes the window. The rest goes when the program ends.
    ///
    /// The surface goes too, because only then does Weston give the keyboard to the
    /// window behind.
    pub fn close(&mut self) -> Result<(), Error> {
        self.request(TOPLEVEL, toplevel::DESTROY, &[])?;
        self.request(XDG_SURFACE, xdg_surface::DESTROY, &[])?;
        self.request(SURFACE, surface::DESTROY, &[])?;
        self.connection.flush()
    }

    /// Shows a picture that fills the window.
    pub fn show_picture(&mut self, picture: &[u32]) -> Result<(), Error> {
        self.console.canvas().draw_picture(picture);
        self.present()
    }

    /// Returns the next input, without waiting. From the first call on, keys only
    /// come out here.
    pub fn next_input(&mut self) -> Result<Option<Input>, Error> {
        self.inputs.get_or_insert([None; MAX_INPUTS]);
        self.handle_events()?;
        let inputs = self.inputs.as_mut().expect("there are some now");
        let first = inputs[0].take();
        inputs.rotate_left(1);
        // A new focus changes the frame.
        self.present()?;
        Ok(first)
    }

    /// Goes back to [`Self::read`].
    pub fn stop_inputs(&mut self) {
        self.inputs = None;
    }

    /// Lets an input wait, unless there are too many.
    fn add_input(&mut self, input: Input) {
        let inputs = self.inputs.iter_mut().flatten();
        if let Some(free) = inputs.into_iter().find(|input| input.is_none()) {
            *free = Some(input);
        }
    }

    /// Shows what was drawn, and waits for a key. Returns nothing at the end, or
    /// once there are bits for [`Self::take_other`].
    pub fn read(&mut self, end: Option<u64>) -> Result<Option<Key>, Error> {
        self.present()?;
        loop {
            self.handle_events()?;
            let now = clock();
            if let Some(held) = &mut self.held
                && now >= held.next
                && let Some((_, every)) = self.repeat
            {
                held.next = now + every;
                let key = held.key;
                self.add_key(key);
            }
            // A new focus changes the frame.
            self.present()?;
            if let Some(key) = self.keys[0].take() {
                self.keys.rotate_left(1);
                return Ok(Some(key));
            }
            if self.other != 0 || end.is_some_and(|end| now >= end) {
                return Ok(None);
            }
            self.wait([end, self.next_repeat()].into_iter().flatten().min())?;
        }
    }

    fn wait_until(&mut self, done: impl Fn(&Self) -> bool) -> Result<(), Error> {
        loop {
            self.connection.flush()?;
            self.handle_events()?;
            if done(self) {
                return Ok(());
            }
            self.wait(None)?;
        }
    }

    /// Waits until something happens, or until the clock reaches a time.
    fn wait(&mut self, end: Option<u64>) -> Result<(), Error> {
        let bits = match end {
            None => self.notification().wait(),
            Some(end) => {
                let left = end.saturating_sub(clock()).min(u32::MAX.into()) as u32;
                let Some(left) = NonZeroU32::new(left) else {
                    return Ok(());
                };
                self.notification().wait_for(left)
            }
        };
        match bits {
            Ok(bits) => self.other |= bits & !EVENTS,
            Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
        Ok(())
    }

    /// Puts everything that was drawn on the screen.
    pub fn present(&mut self) -> Result<(), Error> {
        if core::mem::take(&mut self.old_frame) {
            let (title, active) = (self.title, self.active);
            self.console.canvas().draw_frame(title, active);
        }
        let Some((back, area)) = self.console.canvas().damage() else {
            return self.connection.flush();
        };
        let id = BUFFERS + back as u32;
        self.request(SURFACE, surface::ATTACH, &[id, 0, 0])?;
        let words = [area.left, area.top, area.width, area.height];
        self.request(SURFACE, surface::DAMAGE_BUFFER, &words)?;
        self.request(SURFACE, surface::COMMIT, &[])?;
        self.busy[back as usize] = true;
        let front = 1 - back as usize;
        self.wait_until(|window| !window.busy[front])?;
        self.console.canvas().swap();
        Ok(())
    }

    fn handle_events(&mut self) -> Result<(), Error> {
        let mut buffer = [0; MAX_MESSAGE];
        while let Some(event) = self.connection.next_event(&mut buffer)? {
            let header = Header::read([event[0], event[1]]).ok_or(Error::Disconnected)?;
            let arguments = Reader(&event[HEADER..]);
            self.handle(header, arguments)?.ok_or(Error::Disconnected)?;
        }
        Ok(())
    }

    /// Returns nothing if an argument is missing.
    fn handle(&mut self, header: Header, mut words: Reader) -> Result<Option<()>, Error> {
        macro_rules! next {
            ($kind:ident) => {
                match words.$kind() {
                    Some(value) => value,
                    None => return Ok(None),
                }
            };
        }
        match (header.object, header.opcode) {
            // This program made a mistake.
            (DISPLAY, display_event::ERROR) => return Err(Error::BadArgument),
            (REGISTRY, registry_event::GLOBAL) => {
                let (name, interface, version) = (next!(uint), next!(string), next!(uint));
                let need = NEEDS.iter().position(|(text, ..)| interface.is(text));
                if let Some(i) = need
                    && version >= NEEDS[i].1
                {
                    self.names[i] = Some(name);
                }
            }
            (SYNC, callback_event::DONE) => self.synced = true,
            (WM_BASE, wm_base_event::PING) => {
                self.request(WM_BASE, wm_base::PONG, &[next!(uint)])?;
            }
            (XDG_SURFACE, xdg_surface_event::CONFIGURE) => {
                let serial = next!(uint);
                self.request(XDG_SURFACE, xdg_surface::ACK_CONFIGURE, &[serial])?;
                self.configured = true;
            }
            (TOPLEVEL, toplevel_event::CONFIGURE) => {
                // The size would be a suggestion.
                let _ = (next!(int), next!(int));
                let active = next!(array).contains(&state::ACTIVATED);
                if active != self.active {
                    self.active = active;
                    // Not now, because this can happen while the buffers swap.
                    self.old_frame = true;
                }
            }
            (TOPLEVEL, toplevel_event::CLOSE) => self.add_key(Key::CLOSE),
            (id, buffer_event::RELEASE) if id >= BUFFERS && id - BUFFERS < 2 => {
                self.busy[(id - BUFFERS) as usize] = false;
            }
            (KEYBOARD, keyboard_event::LEAVE) => {
                self.held = None;
                // Nobody will say when these go up.
                for number in 0..=u8::MAX {
                    self.set_down(number, false);
                }
            }
            (KEYBOARD, keyboard_event::KEY) => {
                let (_serial, _time) = (next!(uint), next!(uint));
                let (number, down) = (next!(uint), next!(uint));
                self.key(number as u8, down != 0);
            }
            (KEYBOARD, keyboard_event::MODIFIERS) => {
                let (_serial, pressed) = (next!(uint), next!(uint));
                self.modifiers = pressed | next!(uint) | next!(uint);
            }
            (KEYBOARD, keyboard_event::REPEAT_INFO) => {
                let (rate, delay) = (next!(int), next!(int));
                let (Ok(rate), Ok(delay)) = (u64::try_from(rate), u64::try_from(delay)) else {
                    return Ok(None);
                };
                self.repeat = 1000_u64.checked_div(rate).map(|every| (delay, every));
            }
            (POINTER, pointer_event::ENTER) => {
                let (_serial, _surface) = (next!(uint), next!(uint));
                self.pointer = (from_fixed(next!(int)), from_fixed(next!(int)));
            }
            (POINTER, pointer_event::MOTION) => {
                let _time = next!(uint);
                self.pointer = (from_fixed(next!(int)), from_fixed(next!(int)));
            }
            (POINTER, pointer_event::BUTTON) => {
                let (serial, _time) = (next!(uint), next!(uint));
                match (next!(uint), next!(uint)) {
                    (button::LEFT, 1) => self.click(serial)?,
                    (button::LEFT, _) if core::mem::take(&mut self.button) => {
                        self.add_input(Input::Button(false));
                    }
                    _ => {}
                }
            }
            // The rest doesn't matter here.
            _ => {}
        }
        Ok(Some(()))
    }

    fn click(&mut self, serial: u32) -> Result<(), Error> {
        let (x, y) = self.pointer;
        match self.console.canvas().part(x, y) {
            Part::Title => self.request(TOPLEVEL, toplevel::MOVE, &[SEAT, serial]),
            Part::Close => {
                self.add_key(Key::CLOSE);
                Ok(())
            }
            Part::Other => {
                self.button = true;
                self.add_input(Input::Button(true));
                Ok(())
            }
        }
    }

    /// Remembers that a key is down or up, and reports it if that's new.
    fn set_down(&mut self, number: u8, down: bool) {
        let (word, bit) = (&mut self.down[usize::from(number / 64)], 1 << (number % 64));
        if (*word & bit != 0) != down {
            *word ^= bit;
            self.add_input(Input::Key(number, down));
        }
    }

    fn key(&mut self, number: u8, down: bool) {
        self.set_down(number, down);
        if !down {
            if self.held.is_some_and(|held| held.number == number) {
                self.held = None;
            }
            return;
        }
        let Some(key) = layout::key(number, self.modifiers) else {
            return;
        };
        self.add_key(key);
        self.held = self.repeat.map(|(delay, _)| Held {
            number,
            key,
            next: clock() + delay,
        });
    }

    /// Lets a key wait, unless there are too many.
    fn add_key(&mut self, key: Key) {
        if self.inputs.is_some() {
            if key == Key::CLOSE {
                self.add_input(Input::Close);
            }
            return;
        }
        if let Some(free) = self.keys.iter_mut().find(|key| key.is_none()) {
            *free = Some(key);
        }
    }
}
