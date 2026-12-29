//! The mouse and the keyboard, and who gets their events.

use super::{Fault, Host, Object, Result, Role, Server, Window, send};
use crate::list::List;
use wayland::{
    protocol::{button, keyboard_event, modifier, pointer_event},
    wire::{Writer, to_fixed},
};

/// Keys by their Linux numbers, which Wayland uses.
mod key {
    pub const TAB: u8 = 15;
    pub const LEFT_CONTROL: u8 = 29;
    pub const LEFT_SHIFT: u8 = 42;
    pub const RIGHT_SHIFT: u8 = 54;
    pub const LEFT_ALT: u8 = 56;
    pub const CAPS_LOCK: u8 = 58;
    pub const RIGHT_CONTROL: u8 = 97;
}

pub(super) struct Input {
    x: i32,
    y: i32,
    /// The window under the pointer, or the one where a button went down until
    /// all are up again.
    pointer: Option<Window>,
    /// The window that gets the keys.
    keyboard: Option<Window>,
    /// Whether [`Server::update_focus`] should look which window that is.
    keyboard_may_change: bool,
    /// Mouse buttons that are down, as bits.
    buttons: u32,
    /// The event for the first of them.
    pub(super) press_serial: u32,
    /// The window that follows the pointer.
    moving: Option<Window>,
    /// Keys that are down, as bits.
    keys: [u64; 4],
    caps_lock: bool,
}

impl Input {
    pub const fn new(x: i32, y: i32) -> Self {
        Self {
            x,
            y,
            pointer: None,
            keyboard: None,
            keyboard_may_change: false,
            buttons: 0,
            press_serial: 0,
            moving: None,
            keys: [0; 4],
            caps_lock: false,
        }
    }

    pub fn position(&self) -> (i32, i32) {
        (self.x, self.y)
    }

    pub fn keyboard_focus(&self) -> Option<Window> {
        self.keyboard
    }

    /// Forgets a client that is gone.
    pub fn forget(&mut self, client: usize) {
        self.forget_if(|window| window.client == client);
    }

    /// Forgets a window that isn't on the screen any more.
    pub fn forget_window(&mut self, gone: Window) {
        self.forget_if(|window| window == gone);
    }

    fn forget_if(&mut self, gone: impl Fn(Window) -> bool) {
        for focus in [&mut self.pointer, &mut self.keyboard, &mut self.moving] {
            if focus.is_some_and(&gone) {
                *focus = None;
            }
        }
        self.keyboard_may_change = true;
    }

    fn is_down(&self, key: u8) -> bool {
        self.keys[usize::from(key / 64)] & 1 << (key % 64) != 0
    }

    fn modifiers(&self) -> u32 {
        let any = |keys: &[u8], bit| match keys.iter().any(|key| self.is_down(*key)) {
            true => bit,
            false => 0,
        };
        any(&[key::LEFT_SHIFT, key::RIGHT_SHIFT], modifier::SHIFT)
            | any(&[key::LEFT_CONTROL, key::RIGHT_CONTROL], modifier::CONTROL)
            | any(&[key::LEFT_ALT], modifier::ALT)
    }
}

/// On failure, names the client that has to go.
type Outcome = core::result::Result<(), (usize, Fault)>;

/// The most keyboards or pointers that one client can have.
const MAX_DEVICES: usize = 8;

pub(super) fn is_keyboard(object: Object) -> bool {
    object == Object::Keyboard
}

pub(super) fn is_pointer(object: Object) -> bool {
    matches!(object, Object::Pointer(_))
}

impl Server {
    /// The mouse moved by this much. Down is positive.
    pub fn motion(&mut self, host: &mut impl Host, time: u32, x: i32, y: i32) {
        let old = self.cursor_area();
        let (left, top) = self.input.position();
        self.input.x = left.saturating_add(x).clamp(0, self.width - 1);
        self.input.y = top.saturating_add(y).clamp(0, self.height - 1);
        self.add_damage(old);
        self.add_damage(self.cursor_area());
        if let Some(window) = self.input.moving {
            self.damage_window(window);
            let (x, y) = (self.input.x - left, self.input.y - top);
            let surface = self.surface_mut(window);
            surface.x += x;
            surface.y += y;
            self.damage_window(window);
            return;
        }
        self.settle(host);
        if let Some(window) = self.input.pointer {
            let (x, y) = self.pointer_in(window);
            self.pointer_event(host, window, |id| {
                Writer::new(id, pointer_event::MOTION)
                    .uint(time)
                    .int(x)
                    .int(y)
            });
        }
        self.settle(host);
    }

    /// The mouse is here now, in pixels.
    pub fn move_to(&mut self, host: &mut impl Host, time: u32, x: i32, y: i32) {
        let (left, top) = self.input.position();
        self.motion(host, time, x.saturating_sub(left), y.saturating_sub(top));
    }

    /// A mouse button went down or up. The number is one of
    /// [`wayland::protocol::button`].
    pub fn button(&mut self, host: &mut impl Host, time: u32, number: u32, down: bool) {
        let Some(bit) = number.checked_sub(button::LEFT).filter(|n| *n < 8) else {
            return;
        };
        if (self.input.buttons & 1 << bit != 0) == down {
            return;
        }
        let first = self.input.buttons == 0;
        self.input.buttons ^= 1 << bit;
        let serial = self.next_serial();
        if down && first {
            self.input.press_serial = serial;
            if let Some(window) = self.input.pointer {
                self.raise(window);
            }
        }
        if let Some(window) = self.input.pointer {
            self.pointer_event(host, window, |id| {
                Writer::new(id, pointer_event::BUTTON)
                    .uint(serial)
                    .uint(time)
                    .uint(number)
                    .uint(down.into())
            });
        }
        if self.input.buttons == 0 {
            self.input.moving = None;
        }
        self.settle(host);
    }

    /// A key went down or up, by its Linux number. Repeats don't count.
    pub fn key(&mut self, host: &mut impl Host, time: u32, number: u8, down: bool) {
        if self.input.is_down(number) == down {
            return;
        }
        let before = (self.input.modifiers(), self.input.caps_lock);
        self.input.keys[usize::from(number / 64)] ^= 1 << (number % 64);
        if number == key::CAPS_LOCK && down {
            self.input.caps_lock = !self.input.caps_lock;
        }
        // Alt and tab show the window at the bottom.
        if number == key::TAB && down && self.input.is_down(key::LEFT_ALT) {
            if let Some(window) = self.windows.first() {
                self.raise(window);
            }
            self.settle(host);
            return;
        }
        if let Some(window) = self.input.keyboard {
            let serial = self.next_serial();
            let result = self.send_all(host, window.client, |id| {
                Writer::new(id, keyboard_event::KEY)
                    .uint(serial)
                    .uint(time)
                    .uint(number.into())
                    .uint(down.into())
            });
            let changed = before != (self.input.modifiers(), self.input.caps_lock);
            let result = result.and_then(|()| match changed {
                true => self.send_modifiers(host, window.client),
                false => Ok(()),
            });
            if let Err(fault) = result {
                self.drop_client(host, window.client, fault);
            }
        }
        self.settle(host);
    }

    /// Lets a window follow the pointer while a button is down, if the button
    /// went down on it.
    pub(super) fn start_move(&mut self, window: Window, serial: u32) {
        let pressed = self.input.buttons != 0 && serial == self.input.press_serial;
        if pressed && self.input.pointer == Some(window) {
            self.input.moving = Some(window);
        }
    }

    /// Puts a window above all others, and gives it the keyboard.
    pub(super) fn raise(&mut self, window: Window) {
        self.windows.remove(window);
        self.windows.push(window);
        self.damage_window(window);
        self.input.keyboard_may_change = true;
    }

    /// Finds out which windows have the pointer and the keyboard, and tells
    /// them.
    pub(super) fn update_focus(&mut self, host: &mut impl Host) -> Outcome {
        // While a button is down, the pointer stays with its window.
        let keeps = self.input.buttons != 0 && self.input.pointer.is_some();
        let old = self.input.pointer;
        let below = if keeps { old } else { self.window_below() };
        if old != below {
            self.input.pointer = below;
            let left = old.map_or(Ok(()), |window| self.leave_pointer(host, window));
            let entered = below.map_or(Ok(()), |window| self.enter_pointer(host, window));
            self.either(host, left, entered)?;
        }

        if !core::mem::take(&mut self.input.keyboard_may_change) {
            return Ok(());
        }
        let top = self.windows.last();
        let old = self.input.keyboard;
        if old == top {
            return Ok(());
        }
        self.input.keyboard = top;
        let left = old.map_or(Ok(()), |window| self.leave_keyboard(host, window));
        let entered = top.map_or(Ok(()), |window| self.enter_keyboard(host, window));
        self.either(host, left, entered)
    }

    /// Returns the first failure, and handles the second one if both failed.
    fn either(&mut self, host: &mut impl Host, first: Outcome, second: Outcome) -> Outcome {
        if let (Err((one, _)), Err((other, fault))) = (first, second)
            && one != other
        {
            self.drop_client(host, other, fault);
        }
        first.and(second)
    }

    /// The window that the pointer is on.
    fn window_below(&self) -> Option<Window> {
        let (x, y) = self.input.position();
        let below = |window| self.area(window).is_some_and(|area| area.contains(x, y));
        self.windows.iter().rev().find(|window| below(*window))
    }

    fn leave_pointer(&mut self, host: &mut impl Host, window: Window) -> Outcome {
        let serial = self.next_serial();
        let surface = self.surface(window).id;
        self.pointer_events(host, window, |id| {
            Writer::new(id, pointer_event::LEAVE)
                .uint(serial)
                .uint(surface)
        })
    }

    fn enter_pointer(&mut self, host: &mut impl Host, window: Window) -> Outcome {
        let serial = self.next_serial();
        let surface = self.surface(window).id;
        let (x, y) = self.pointer_in(window);
        self.pointer_events(host, window, |id| {
            Writer::new(id, pointer_event::ENTER)
                .uint(serial)
                .uint(surface)
                .int(x)
                .int(y)
        })
    }

    fn leave_keyboard(&mut self, host: &mut impl Host, window: Window) -> Outcome {
        let serial = self.next_serial();
        let surface = self.surface(window).id;
        self.send_all(host, window.client, |id| {
            Writer::new(id, keyboard_event::LEAVE)
                .uint(serial)
                .uint(surface)
        })
        .and_then(|()| self.configure(host, window))
        .map_err(|fault| (window.client, fault))
    }

    fn enter_keyboard(&mut self, host: &mut impl Host, window: Window) -> Outcome {
        for id in self.all(window.client, is_keyboard).iter() {
            self.send_enter(host, window, id)
                .map_err(|fault| (window.client, fault))?;
        }
        self.configure(host, window)
            .map_err(|fault| (window.client, fault))
    }

    /// Tells one keyboard object that a window has the keys.
    fn send_enter(&mut self, host: &mut impl Host, window: Window, id: u32) -> Result {
        let serial = self.next_serial();
        let surface = self.surface(window).id;
        // More than anyone can press. The rest wouldn't fit.
        let mut down = [0; 16];
        let keys = (0..=u8::MAX).filter(|key| self.input.is_down(*key));
        let count = down
            .iter_mut()
            .zip(keys)
            .map(|(slot, key)| *slot = key.into())
            .count();
        let mut event = Writer::new(id, keyboard_event::ENTER)
            .uint(serial)
            .uint(surface)
            .array(down[..count].iter().copied());
        send(host, window.client, &mut event)?;
        send(host, window.client, &mut self.modifiers_event(id))
    }

    /// A client asked for a keyboard while it already has the focus.
    pub(super) fn new_keyboard(&mut self, host: &mut impl Host, client: usize, id: u32) -> Result {
        match self.input.keyboard {
            Some(window) if window.client == client => self.send_enter(host, window, id),
            _ => Ok(()),
        }
    }

    /// The same for a mouse.
    pub(super) fn new_pointer(&mut self, host: &mut impl Host, client: usize, id: u32) -> Result {
        let Some(window) = self.input.pointer.filter(|w| w.client == client) else {
            return Ok(());
        };
        let serial = self.next_serial();
        let (x, y) = self.pointer_in(window);
        let mut event = Writer::new(id, pointer_event::ENTER)
            .uint(serial)
            .uint(self.surface(window).id)
            .int(x)
            .int(y);
        send(host, client, &mut event)?;
        self.end_pointer_events(host, client, id)
    }

    fn modifiers_event(&mut self, id: u32) -> Writer {
        let locked = match self.input.caps_lock {
            true => modifier::CAPS_LOCK,
            false => 0,
        };
        Writer::new(id, keyboard_event::MODIFIERS)
            .uint(self.next_serial())
            .uint(self.input.modifiers())
            .uint(0)
            .uint(locked)
            .uint(0)
    }

    fn send_modifiers(&mut self, host: &mut impl Host, client: usize) -> Result {
        for id in self.all(client, is_keyboard).iter() {
            send(host, client, &mut self.modifiers_event(id))?;
        }
        Ok(())
    }

    /// Where the pointer is in a window, as fixed-point numbers.
    fn pointer_in(&self, window: Window) -> (i32, i32) {
        let surface = self.surface(window);
        let (x, y) = self.input.position();
        (to_fixed(x - surface.x), to_fixed(y - surface.y))
    }

    fn pointer_event(
        &mut self,
        host: &mut impl Host,
        window: Window,
        event: impl Fn(u32) -> Writer,
    ) {
        if let Err((client, fault)) = self.pointer_events(host, window, event) {
            self.drop_client(host, client, fault);
        }
    }

    /// Sends an event to all the client's pointers, with the end of the frame.
    fn pointer_events(
        &mut self,
        host: &mut impl Host,
        window: Window,
        event: impl Fn(u32) -> Writer,
    ) -> Outcome {
        self.all(window.client, is_pointer)
            .iter()
            .try_for_each(|id| {
                send(host, window.client, &mut event(id))?;
                self.end_pointer_events(host, window.client, id)
            })
            .map_err(|fault| (window.client, fault))
    }

    fn end_pointer_events(&mut self, host: &mut impl Host, client: usize, id: u32) -> Result {
        match self.client(client).objects[id as usize] {
            Some(Object::Pointer(true)) => {
                send(host, client, &mut Writer::new(id, pointer_event::FRAME))
            }
            _ => Ok(()),
        }
    }

    /// Sends an event to all keyboards of a client.
    fn send_all(
        &mut self,
        host: &mut impl Host,
        client: usize,
        event: impl Fn(u32) -> Writer,
    ) -> Result {
        self.all(client, is_keyboard)
            .iter()
            .try_for_each(|id| send(host, client, &mut event(id)))
    }

    /// The ids of a client's objects of one kind.
    fn all(&self, client: usize, kind: fn(Object) -> bool) -> List<u32, MAX_DEVICES> {
        let mut ids = List::EMPTY;
        let objects = self.clients[client].iter().flat_map(|c| &c.objects);
        for (id, object) in (0..).zip(objects) {
            // `has_room_for` makes sure that they fit.
            if object.is_some_and(kind) {
                ids.push(id);
            }
        }
        ids
    }

    /// Whether the client may have one more object of a kind.
    pub(super) fn has_room_for(&self, client: usize, kind: fn(Object) -> bool) -> bool {
        self.all(client, kind).iter().len() < MAX_DEVICES
    }

    /// Moves a new window to the first place where none is yet, and shows it.
    pub(super) fn show(&mut self, window: Window) {
        let Some(buffer) = self.surface(window).buffer else {
            return;
        };
        if let Role::Toplevel(_) = self.surface(window).role {
            let fits = |at: i32, size: i32, all: i32| at.min(all - size).max(0);
            let place = |i: i32| {
                let x = fits(40 + i * 56, buffer.width, self.width);
                let y = fits(40 + i * 40, buffer.height, self.height);
                (x, y)
            };
            let is_free = |at: &(i32, i32)| {
                let mut others = self.windows.iter().map(|other| self.surface(other));
                !others.any(|other| (other.x, other.y) == *at)
            };
            let at = (0..8).map(place).find(is_free).unwrap_or(place(0));
            let surface = self.surface_mut(window);
            (surface.x, surface.y) = at;
        }
        self.raise(window);
    }

    /// Takes a window off the screen. Its buffer must still be there.
    pub(super) fn hide(&mut self, window: Window) {
        self.damage_window(window);
        self.windows.remove(window);
        self.input.forget_window(window);
    }
}
