//! A window with a console in it.

use crate::{
    connection::{Connection, EVENTS},
    frame::{Buffers, Look, Part, buffer_bytes, outer_size},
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
        DISPLAY, buffer, buffer_event, button, callback_event, capability as ability, compositor,
        display, display_event, format, keyboard_event, pointer, pointer_event, registry,
        registry_event, seat, shm, shm_pool, state, surface, toplevel, toplevel_event, wm_base,
        wm_base_event, xdg_surface, xdg_surface_event,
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
/// Each buffer has its own pool, so that they can get larger one after the other.
const POOLS: [u32; 2] = [10, 12];
const BUFFERS: [u32; 2] = [11, 13];
const SURFACE: u32 = 14;
const XDG_SURFACE: u32 = 15;
const TOPLEVEL: u32 = 16;
/// A mouse cursor that nobody can see, once it's needed.
const CURSOR: u32 = 17;
const CURSOR_POOL: u32 = 18;
const CURSOR_BUFFER: u32 = 19;

/// What it needs from the compositor, with the lowest and highest version and the id.
const NEEDS: [(&str, u32, u32, u32); 4] = [
    ("wl_compositor", 4, 4, COMPOSITOR),
    ("wl_shm", 1, 1, SHM),
    ("wl_seat", 5, 5, SEAT),
    // From version 5 on, it says what it can do with windows.
    ("xdg_wm_base", 1, 5, WM_BASE),
];

/// Switches between a window and the full screen.
const F11: u8 = 87;

/// Two clicks within this many milliseconds are a double click.
const DOUBLE_CLICK: u32 = 400;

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

/// What the compositor wants the window to be.
#[derive(Clone, Copy, Default)]
struct Wish {
    /// Width and height. Zeros leave it to the program.
    size: (u32, u32),
    active: bool,
    maximized: bool,
    fullscreen: bool,
}

pub struct Window {
    connection: Connection,
    console: Console<Buffers>,
    title: &'static str,
    /// The compositor's numbers and versions for [`NEEDS`].
    names: [Option<(u32, u32)>; NEEDS.len()],
    synced: bool,
    now: Wish,
    /// What comes with the next serial.
    next: Wish,
    /// What it should become, with the serial for the answer.
    wish: Option<(u32, Wish)>,
    /// The size to go back to.
    normal: (u32, u32),
    can_maximize: bool,
    can_fullscreen: bool,
    /// Whether the program makes use of more room.
    can_resize: bool,
    /// Whether the program shows whole pictures, and not text or rectangles.
    pictures: bool,
    /// When someone last clicked on the title, by the compositor's clock.
    title_click: Option<u32>,
    /// Whether to draw the frame again.
    old_frame: bool,
    /// Which buffers the compositor uses.
    busy: [bool; 2],
    pointer: (i32, i32),
    /// How far to the right that went, until the program asks.
    moved: i32,
    /// The serial from when the mouse came, if it's over the window.
    entered: Option<u32>,
    has_cursor: bool,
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
        let connection = unsafe { Connection::new(compositor, space, memory) }?;
        static mut CELLS: Cells = NO_CELLS;
        let cells = &raw mut CELLS;
        // SAFETY: only this function uses them, and it only runs once.
        let cells = unsafe { &mut *cells };
        let mut window = Self {
            connection,
            console: Console::new(Buffers::new(size), cells),
            title,
            names: [None; NEEDS.len()],
            synced: false,
            now: Wish::default(),
            next: Wish::default(),
            wish: None,
            normal: outer_size(size),
            can_maximize: false,
            can_fullscreen: false,
            can_resize: false,
            pictures: false,
            title_click: None,
            old_frame: true,
            busy: [false; 2],
            pointer: (0, 0),
            moved: 0,
            entered: None,
            has_cursor: false,
            button: false,
            modifiers: 0,
            repeat: None,
            held: None,
            keys: [None; MAX_KEYS],
            inputs: None,
            down: [0; 4],
            other: 0,
        };
        window.set_up()?;
        Ok(window)
    }

    fn set_up(&mut self) -> Result<(), Error> {
        self.request(DISPLAY, display::GET_REGISTRY, &[REGISTRY])?;
        self.request(DISPLAY, display::SYNC, &[SYNC])?;
        self.wait_until(|window| window.synced)?;
        for ((text, _, _, id), name) in NEEDS.into_iter().zip(self.names) {
            let (name, version) = name.ok_or(Error::NoDevice)?;
            let bind = Writer::new(REGISTRY, registry::BIND)
                .uint(name)
                .string(text)
                .uint(version)
                .uint(id);
            self.connection.send(bind)?;
        }
        self.request(SEAT, seat::GET_KEYBOARD, &[KEYBOARD])?;
        self.request(SEAT, seat::GET_POINTER, &[POINTER])?;
        for index in 0..2 {
            self.prepare(index, self.normal)?;
        }
        self.console.canvas().lay_out(true, None);
        // What it drew before went nowhere.
        self.console.clear();
        self.request(COMPOSITOR, compositor::CREATE_SURFACE, &[SURFACE])?;
        self.request(WM_BASE, wm_base::GET_XDG_SURFACE, &[XDG_SURFACE, SURFACE])?;
        self.request(XDG_SURFACE, xdg_surface::GET_TOPLEVEL, &[TOPLEVEL])?;
        let title = Writer::new(TOPLEVEL, toplevel::SET_TITLE).string(self.title);
        self.connection.send(title)?;
        let (width, height) = self.normal;
        self.request(TOPLEVEL, toplevel::SET_MIN_SIZE, &[width, height])?;
        self.request(TOPLEVEL, toplevel::SET_MAX_SIZE, &[width, height])?;
        self.request(SURFACE, surface::COMMIT, &[])?;
        self.wait_until(|window| window.wish.is_some())?;
        // Nothing may be shown before the first answer.
        if let Some((serial, wish)) = self.wish.take() {
            self.fulfill(serial, wish, true)?;
        }
        self.present()
    }

    /// Lets people make the window larger, for programs that use
    /// [`Self::show_picture`].
    pub fn allow_resize(&mut self) -> Result<(), Error> {
        self.can_resize = true;
        // For new buttons.
        self.old_frame = true;
        self.request(TOPLEVEL, toplevel::SET_MAX_SIZE, &[0, 0])
    }

    /// Gives a buffer that the compositor doesn't use another size. What was on it is
    /// lost.
    fn prepare(&mut self, index: usize, size: (u32, u32)) -> Result<(), Error> {
        let (pool, id) = (POOLS[index], BUFFERS[index]);
        let mut slot = self.console.canvas().slot(index);
        if slot.size != (0, 0) {
            self.request(id, buffer::DESTROY, &[])?;
        }
        let bytes = buffer_bytes(size);
        if bytes > slot.capacity {
            if slot.capacity > 0 {
                self.request(pool, shm_pool::DESTROY, &[])?;
                self.connection.unshare(slot.address, slot.capacity);
            }
            // More than needed the next times, because sizes often change step by step.
            slot.capacity = if slot.capacity == 0 {
                bytes
            } else {
                bytes + bytes / 8
            };
            slot.address = self.connection.share(slot.capacity)?;
            self.request(SHM, shm::CREATE_POOL, &[pool, slot.capacity as u32])?;
        }
        slot.size = size;
        let (width, height) = size;
        let words = [id, 0, width, height, width * 4, format::XRGB];
        self.request(pool, shm_pool::CREATE_BUFFER, &words)?;
        // SAFETY: that much is mapped there, and it stays. Each buffer has its own.
        unsafe { self.console.canvas().set_slot(index, slot) };
        Ok(())
    }

    /// Becomes what the compositor wants. Everything drawn must be on the screen
    /// already. Without `keep`, the program draws its part again.
    fn fulfill(&mut self, serial: u32, wish: Wish, keep: bool) -> Result<(), Error> {
        let own = outer_size(self.console.size());
        let size = match wish.size {
            size if wish.maximized || wish.fullscreen => size,
            size if self.can_resize && size != (0, 0) => (size.0.max(own.0), size.1.max(own.1)),
            _ => self.normal,
        };
        let size = if size.0 == 0 || size.1 == 0 {
            self.normal
        } else {
            size
        };
        if !wish.maximized && !wish.fullscreen {
            self.normal = size;
        }
        let canvas = self.console.canvas();
        let (back, place) = (canvas.back(), canvas.place());
        let is_new_size = canvas.slot(back).size != size;
        if is_new_size || wish.fullscreen != self.now.fullscreen {
            if is_new_size {
                self.prepare(back, size)?;
            }
            let from = keep.then_some(place);
            self.console.canvas().lay_out(!wish.fullscreen, from);
        }
        let was_fullscreen = self.now.fullscreen;
        self.now = wish;
        self.old_frame = true;
        if wish.fullscreen != was_fullscreen {
            self.choose_cursor()?;
        }
        self.request(XDG_SURFACE, xdg_surface::ACK_CONFIGURE, &[serial])
    }

    /// Hides the mouse on the full screen. Must run again whenever the mouse comes back.
    fn choose_cursor(&mut self) -> Result<(), Error> {
        let Some(serial) = self.entered else {
            return Ok(());
        };
        if !self.now.fullscreen {
            // The compositor's own.
            return self.request(POINTER, pointer::SET_CURSOR, &[serial, 0, 0, 0]);
        }
        if !self.has_cursor {
            self.has_cursor = true;
            let address = self.connection.share(4)?;
            // SAFETY: that much is mapped there now, and nothing else uses it.
            // Zeros are transparent.
            unsafe { (address as *mut u32).write_volatile(0) };
            self.request(COMPOSITOR, compositor::CREATE_SURFACE, &[CURSOR])?;
            self.request(SHM, shm::CREATE_POOL, &[CURSOR_POOL, 4])?;
            let words = [CURSOR_BUFFER, 0, 1, 1, 4, format::ARGB];
            self.request(CURSOR_POOL, shm_pool::CREATE_BUFFER, &words)?;
        }
        self.request(POINTER, pointer::SET_CURSOR, &[serial, CURSOR, 0, 0])?;
        self.request(CURSOR, surface::ATTACH, &[CURSOR_BUFFER, 0, 0])?;
        self.request(CURSOR, surface::DAMAGE_BUFFER, &[0, 0, 1, 1])?;
        self.request(CURSOR, surface::COMMIT, &[])
    }

    /// How far from the left of the last picture the mouse is, and how wide that
    /// picture is on the screen. There is nothing if the mouse is somewhere else, or if
    /// the keyboard belongs to another window.
    pub fn pointer(&mut self) -> Option<(i32, i32)> {
        let picture = self.console.canvas().picture();
        if self.entered.is_none() || !self.now.active || picture.width == 0 {
            return None;
        }
        let x = self.pointer.0 - picture.left as i32;
        let width = picture.width as i32;
        Some((x.clamp(0, width - 1), width))
    }

    /// How far to the right the mouse moved over the window since the last call. Unlike the
    /// places from [`Self::pointer`], this has everything since the mouse came.
    pub fn take_moved(&mut self) -> i32 {
        core::mem::take(&mut self.moved)
    }

    fn look(&self) -> Look {
        Look {
            active: self.now.active,
            can_maximize: self.can_resize && self.can_maximize,
            can_resize: self.can_resize && self.can_maximize && !self.now.maximized,
        }
    }

    fn request(&mut self, id: u32, opcode: u16, words: &[u32]) -> Result<(), Error> {
        let request = Writer::new(id, opcode);
        let request = words.iter().fold(request, |r, word| r.uint(*word));
        self.connection.send(request)
    }

    /// Everything works like in [`rt::display`]. What was drawn may only show up in
    /// [`Self::read`].
    pub fn console(&mut self) -> &mut Console<Buffers> {
        if core::mem::take(&mut self.pictures) {
            self.console.canvas().clear_inside();
        }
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

    /// Shows a picture with the size that the window was opened with. If the window is
    /// larger by now, so is the picture.
    pub fn show_picture(&mut self, picture: &[u32]) -> Result<(), Error> {
        self.pictures = true;
        if let Some((serial, wish)) = self.wish.take() {
            self.fulfill(serial, wish, false)?;
        }
        self.console.canvas().draw_picture(picture);
        self.show_drawing()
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
        self.show_drawing()?;
        // A new size waits for the next picture, which would be the wrong size now.
        while !self.pictures
            && let Some((serial, wish)) = self.wish.take()
        {
            self.fulfill(serial, wish, true)?;
            self.show_drawing()?;
        }
        Ok(())
    }

    fn show_drawing(&mut self) -> Result<(), Error> {
        if core::mem::take(&mut self.old_frame) {
            let (title, look) = (self.title, self.look());
            self.console.canvas().draw_frame(title, look);
        }
        let Some((back, area)) = self.console.canvas().damage() else {
            return self.connection.flush();
        };
        self.request(SURFACE, surface::ATTACH, &[BUFFERS[back], 0, 0])?;
        let words = [area.left, area.top, area.width, area.height];
        self.request(SURFACE, surface::DAMAGE_BUFFER, &words)?;
        self.request(SURFACE, surface::COMMIT, &[])?;
        self.busy[back] = true;
        let front = 1 - back;
        self.wait_until(|window| !window.busy[front])?;
        let size = self.console.canvas().slot(back).size;
        if self.console.canvas().slot(front).size != size {
            self.prepare(front, size)?;
        }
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
                    self.names[i] = Some((name, version.min(NEEDS[i].2)));
                }
            }
            (SYNC, callback_event::DONE) => self.synced = true,
            (WM_BASE, wm_base_event::PING) => {
                self.request(WM_BASE, wm_base::PONG, &[next!(uint)])?;
            }
            (XDG_SURFACE, xdg_surface_event::CONFIGURE) => {
                // Not now, because this can happen while the buffers swap.
                self.wish = Some((next!(uint), self.next));
            }
            (TOPLEVEL, toplevel_event::CONFIGURE) => {
                let (width, height) = (next!(int), next!(int));
                let states = next!(array);
                self.next = Wish {
                    size: (width.max(0) as u32, height.max(0) as u32),
                    active: states.contains(&state::ACTIVATED),
                    maximized: states.contains(&state::MAXIMIZED),
                    fullscreen: states.contains(&state::FULLSCREEN),
                };
            }
            (TOPLEVEL, toplevel_event::WM_CAPABILITIES) => {
                let all = next!(array);
                self.can_maximize = all.contains(&ability::MAXIMIZE);
                self.can_fullscreen = all.contains(&ability::FULLSCREEN);
            }
            (TOPLEVEL, toplevel_event::CLOSE) => self.add_key(Key::CLOSE),
            (id, buffer_event::RELEASE) if BUFFERS.contains(&id) => {
                self.busy[usize::from(id == BUFFERS[1])] = false;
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
                self.key(number as u8, down != 0)?;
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
                let (serial, _surface) = (next!(uint), next!(uint));
                self.pointer = (from_fixed(next!(int)), from_fixed(next!(int)));
                self.entered = Some(serial);
                // Otherwise it's the usual one anyway.
                if self.now.fullscreen {
                    self.choose_cursor()?;
                }
            }
            (POINTER, pointer_event::LEAVE) => self.entered = None,
            (POINTER, pointer_event::MOTION) => {
                let _time = next!(uint);
                let before = self.pointer.0;
                self.pointer = (from_fixed(next!(int)), from_fixed(next!(int)));
                self.moved += self.pointer.0 - before;
            }
            (POINTER, pointer_event::BUTTON) => {
                let (serial, time) = (next!(uint), next!(uint));
                match (next!(uint), next!(uint)) {
                    (button::LEFT, 1) => self.click(serial, time)?,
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

    fn switch_maximized(&mut self) -> Result<(), Error> {
        let request = match self.now.maximized {
            true => toplevel::UNSET_MAXIMIZED,
            false => toplevel::SET_MAXIMIZED,
        };
        self.request(TOPLEVEL, request, &[])
    }

    fn switch_fullscreen(&mut self) -> Result<(), Error> {
        match self.now.fullscreen {
            true => self.request(TOPLEVEL, toplevel::UNSET_FULLSCREEN, &[]),
            // On any screen.
            false => self.request(TOPLEVEL, toplevel::SET_FULLSCREEN, &[0]),
        }
    }

    fn click(&mut self, serial: u32, time: u32) -> Result<(), Error> {
        let ((x, y), look) = (self.pointer, self.look());
        let last = self.title_click.take();
        match self.console.canvas().part(x, y, look) {
            Part::Title => {
                let is_double = last.is_some_and(|last| time.wrapping_sub(last) < DOUBLE_CLICK);
                if is_double && look.can_maximize {
                    return self.switch_maximized();
                }
                self.title_click = Some(time);
                self.request(TOPLEVEL, toplevel::MOVE, &[SEAT, serial])
            }
            Part::Maximize => self.switch_maximized(),
            Part::Edge(edges) => self.request(TOPLEVEL, toplevel::RESIZE, &[SEAT, serial, edges]),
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

    fn key(&mut self, number: u8, down: bool) -> Result<(), Error> {
        if number == F11 && self.can_resize && self.can_fullscreen {
            return match down {
                true => self.switch_fullscreen(),
                false => Ok(()),
            };
        }
        self.set_down(number, down);
        if !down {
            if self.held.is_some_and(|held| held.number == number) {
                self.held = None;
            }
            return Ok(());
        }
        let Some(key) = layout::key(number, self.modifiers) else {
            return Ok(());
        };
        self.add_key(key);
        self.held = self.repeat.map(|(delay, _)| Held {
            number,
            key,
            next: clock() + delay,
        });
        Ok(())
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
