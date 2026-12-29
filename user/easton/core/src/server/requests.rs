//! What clients can ask for.

use super::{
    Buffer, Client, Fault, GLOBALS, Host, MAX_OBJECTS, Object, Pool, Result, Role, Server, Surface,
    Window,
    input::{is_keyboard, is_pointer},
    send,
};
use crate::{geometry::Rect, list::List};
use wayland::{
    protocol::{
        DISPLAY, buffer_event, callback_event, compositor, display, display_event, format,
        keyboard, keyboard_event, output_event, pointer, popup, popup_event, positioner, region,
        registry, registry_event, seat, seat_event, shm, shm_event, shm_pool, surface,
        surface_event, toplevel, wm_base, xdg_surface,
    },
    wire::{HEADER, Header, Reader, Writer},
};

/// Codes of `wl_display.error`.
const INVALID_OBJECT: u32 = 0;
const INVALID_METHOD: u32 = 1;
const NO_MEMORY: u32 = 2;
/// Codes of `wl_shm.error`.
const INVALID_FORMAT: u32 = 0;
const INVALID_STRIDE: u32 = 1;
const INVALID_FD: u32 = 2;
/// Codes of `wl_surface.error`.
const INVALID_SCALE: u32 = 0;
const INVALID_TRANSFORM: u32 = 1;
const DEFUNCT_ROLE: u32 = 4;
/// Codes of `xdg_surface.error` and `xdg_wm_base.error`.
const NOT_CONSTRUCTED: u32 = 1;
const ALREADY_CONSTRUCTED: u32 = 2;
const UNCONFIGURED_BUFFER: u32 = 3;
const INVALID_SERIAL: u32 = 4;
const XDG_DEFUNCT_ROLE: u32 = 6;
const OTHER_ROLE: u32 = 0;

/// The one touch screens would have. Asking for it without one is an error.
const MISSING_CAPABILITY: u32 = 0;

/// The seat has a mouse and a keyboard.
const CAPABILITIES: u32 = 1 | 2;

const NO_KEYMAP: u32 = 0;
/// Per second, and after how many milliseconds it starts.
const REPEAT_RATE: i32 = 25;
const REPEAT_DELAY: i32 = 500;

const MODE_CURRENT_PREFERRED: u32 = 1 | 2;
const REFRESH_MILLIHERTZ: i32 = 60_000;

/// No client needs buffers with longer sides than this.
const MAX_SIDE: i32 = 1 << 14;

/// Handles the requests of one message.
struct Request<'a, H> {
    server: &'a mut Server,
    host: &'a mut H,
    client: usize,
    /// The object it is for.
    id: u32,
    arguments: Reader<'a>,
}

impl Server {
    pub(super) fn request(
        &mut self,
        host: &mut impl Host,
        client: usize,
        message: &[u32],
    ) -> Result {
        let header = message.first_chunk::<HEADER>();
        let header = header.and_then(|header| Header::read(*header));
        let header = header.filter(|header| header.length == message.len());
        let Some(Header {
            object: id, opcode, ..
        }) = header
        else {
            return Err(Fault::Error(DISPLAY, INVALID_METHOD, "malformed message"));
        };
        let Some(object) = self.client(client).get(id) else {
            return Err(Fault::Error(DISPLAY, INVALID_OBJECT, "no such object"));
        };
        Request {
            server: self,
            host,
            client,
            id,
            arguments: Reader(&message[HEADER..]),
        }
        .handle(object, opcode)
    }

    /// Removes an object, and tells the client that it can use the id again.
    pub(super) fn delete(&mut self, host: &mut impl Host, client: usize, id: u32) -> Result {
        self.client(client).objects[id as usize] = None;
        let mut event = Writer::new(DISPLAY, display_event::DELETE_ID).uint(id);
        send(host, client, &mut event)
    }
}

impl Client {
    fn get(&self, id: u32) -> Option<Object> {
        *self.objects.get(id as usize)?
    }

    fn pool(&mut self, index: u8) -> &mut Pool {
        self.pools[usize::from(index)]
            .as_mut()
            .expect("whatever uses a pool keeps it")
    }
}

impl<H: Host> Request<'_, H> {
    fn handle(&mut self, object: Object, opcode: u16) -> Result {
        match object {
            Object::Display => match opcode {
                display::SYNC => self.sync(),
                display::GET_REGISTRY => self.get_registry(),
                _ => self.unknown(),
            },
            Object::Registry => match opcode {
                registry::BIND => self.bind(),
                _ => self.unknown(),
            },
            Object::Compositor => match opcode {
                compositor::CREATE_SURFACE => self.create_surface(),
                compositor::CREATE_REGION => self.create(Object::Region).map(|_| ()),
                _ => self.unknown(),
            },
            Object::Region => match opcode {
                region::DESTROY => self.delete(),
                // Every part of a surface takes input, and none is skipped.
                region::ADD | region::SUBTRACT => Ok(()),
                _ => self.unknown(),
            },
            Object::Shm => match opcode {
                shm::CREATE_POOL => self.create_pool(),
                _ => self.unknown(),
            },
            Object::Pool(index) => match opcode {
                shm_pool::CREATE_BUFFER => self.create_buffer(index),
                shm_pool::DESTROY => {
                    self.release_pool(index);
                    self.delete()
                }
                shm_pool::RESIZE => self.resize_pool(index),
                _ => self.unknown(),
            },
            Object::Buffer(buffer) => match opcode {
                wayland::protocol::buffer::DESTROY => self.destroy_buffer(buffer),
                _ => self.unknown(),
            },
            Object::Surface(index) => self.surface_request(index.into(), opcode),
            Object::Seat(version) => match opcode {
                seat::GET_POINTER => self.get_pointer(version >= 5),
                seat::GET_KEYBOARD => self.get_keyboard(version >= 4),
                seat::GET_TOUCH => self.error(MISSING_CAPABILITY, "there is no touch screen"),
                seat::RELEASE => self.delete(),
                _ => self.unknown(),
            },
            Object::Pointer(_) => match opcode {
                pointer::SET_CURSOR => self.set_cursor(),
                pointer::RELEASE => self.delete(),
                _ => self.unknown(),
            },
            Object::Keyboard => match opcode {
                keyboard::RELEASE => self.delete(),
                _ => self.unknown(),
            },
            Object::WmBase => match opcode {
                wm_base::DESTROY => self.delete(),
                wm_base::CREATE_POSITIONER => self.create(Object::Positioner).map(|_| ()),
                wm_base::GET_XDG_SURFACE => self.get_xdg_surface(),
                wm_base::PONG => Ok(()),
                _ => self.unknown(),
            },
            // Popups never show up, so it doesn't matter where they would.
            Object::Positioner => match opcode {
                positioner::DESTROY => self.delete(),
                1..=positioner::SET_OFFSET => Ok(()),
                _ => self.unknown(),
            },
            Object::XdgSurface(index) => self.xdg_surface_request(index.into(), opcode),
            Object::Toplevel(index) => self.toplevel_request(index.into(), opcode),
            Object::Popup(index) => match opcode {
                popup::DESTROY => self.destroy_role(index.into()),
                popup::GRAB => Ok(()),
                _ => self.unknown(),
            },
            Object::Callback | Object::Output => self.unknown(),
        }
    }

    // Small helpers.

    fn error<T>(&self, code: u32, text: &'static str) -> Result<T> {
        Err(Fault::Error(self.id, code, text))
    }

    fn unknown(&self) -> Result {
        self.error(INVALID_METHOD, "no such request")
    }

    fn argument<T>(&self, value: Option<T>) -> Result<T> {
        let fault = Fault::Error(self.id, INVALID_METHOD, "missing argument");
        value.ok_or(fault)
    }

    fn uint(&mut self) -> Result<u32> {
        let value = self.arguments.uint();
        self.argument(value)
    }

    fn int(&mut self) -> Result<i32> {
        let value = self.arguments.int();
        self.argument(value)
    }

    fn state(&mut self) -> &mut Client {
        self.server.client(self.client)
    }

    /// Reads the id of an object that must exist, or zero for none.
    fn object(&mut self) -> Result<Option<Object>> {
        let id = self.uint()?;
        if id == 0 {
            return Ok(None);
        }
        match self.state().get(id) {
            Some(object) => Ok(Some(object)),
            None => self.error(INVALID_OBJECT, "no such object"),
        }
    }

    fn send(&mut self, mut event: Writer) -> Result {
        send(self.host, self.client, &mut event)
    }

    /// Reads a new id and makes it stand for an object.
    fn create(&mut self, object: Object) -> Result<u32> {
        let id = self.uint()?;
        self.create_at(id, object)
    }

    fn create_at(&mut self, id: u32, object: Object) -> Result<u32> {
        if id as usize >= MAX_OBJECTS {
            return Err(Fault::Error(DISPLAY, NO_MEMORY, "too many objects"));
        }
        if id == 0 || self.state().get(id).is_some() {
            return Err(Fault::Error(DISPLAY, INVALID_OBJECT, "the id is taken"));
        }
        self.state().objects[id as usize] = Some(object);
        Ok(id)
    }

    /// Removes the object that the request is for.
    fn delete(&mut self) -> Result {
        self.server.delete(self.host, self.client, self.id)
    }

    fn window(&self, surface: usize) -> Window {
        Window {
            client: self.client,
            surface,
        }
    }

    fn surface(&mut self, index: usize) -> &mut Surface {
        let window = self.window(index);
        self.server.surface_mut(window)
    }

    // The display and the registry.

    fn sync(&mut self) -> Result {
        let id = self.create(Object::Callback)?;
        let serial = self.server.next_serial();
        self.send(Writer::new(id, callback_event::DONE).uint(serial))?;
        self.server.delete(self.host, self.client, id)
    }

    fn get_registry(&mut self) -> Result {
        let id = self.create(Object::Registry)?;
        for (name, (interface, version)) in (1..).zip(GLOBALS) {
            let event = Writer::new(id, registry_event::GLOBAL)
                .uint(name)
                .string(interface)
                .uint(version);
            self.send(event)?;
        }
        Ok(())
    }

    fn bind(&mut self) -> Result {
        let name = self.uint()?;
        let interface = self.arguments.string();
        let interface = self.argument(interface)?;
        let version = self.uint()?;
        let global = (name as usize).checked_sub(1).and_then(|i| GLOBALS.get(i));
        let Some((expected, newest)) = global.filter(|(text, _)| interface.is(text)) else {
            return self.error(INVALID_OBJECT, "no such global");
        };
        if version == 0 || version > *newest {
            return self.error(INVALID_OBJECT, "no such version");
        }
        match *expected {
            "wl_compositor" => self.create(Object::Compositor).map(|_| ()),
            "wl_shm" => {
                let id = self.create(Object::Shm)?;
                for format in [format::ARGB, format::XRGB] {
                    self.send(Writer::new(id, shm_event::FORMAT).uint(format))?;
                }
                Ok(())
            }
            "wl_seat" => {
                let id = self.create(Object::Seat(version))?;
                self.send(Writer::new(id, seat_event::CAPABILITIES).uint(CAPABILITIES))?;
                match version {
                    1 => Ok(()),
                    _ => self.send(Writer::new(id, seat_event::NAME).string("seat0")),
                }
            }
            "wl_output" => {
                let id = self.create(Object::Output)?;
                self.describe_output(id, version)
            }
            _ => self.create(Object::WmBase).map(|_| ()),
        }
    }

    fn describe_output(&mut self, id: u32, version: u32) -> Result {
        let (width, height) = (self.server.width, self.server.height);
        // At the top left, of unknown size and kind, and not turned.
        let geometry = Writer::new(id, output_event::GEOMETRY)
            .int(0)
            .int(0)
            .int(0)
            .int(0)
            .int(0)
            .string("Minux")
            .string("screen")
            .int(0);
        self.send(geometry)?;
        let mode = Writer::new(id, output_event::MODE)
            .uint(MODE_CURRENT_PREFERRED)
            .int(width)
            .int(height)
            .int(REFRESH_MILLIHERTZ);
        self.send(mode)?;
        if version < 2 {
            return Ok(());
        }
        self.send(Writer::new(id, output_event::SCALE).int(1))?;
        self.send(Writer::new(id, output_event::DONE))
    }

    // Input devices.

    fn get_pointer(&mut self, frames: bool) -> Result {
        self.check_room(is_pointer)?;
        let id = self.create(Object::Pointer(frames))?;
        self.server.new_pointer(self.host, self.client, id)
    }

    fn get_keyboard(&mut self, repeats: bool) -> Result {
        self.check_room(is_keyboard)?;
        let id = self.create(Object::Keyboard)?;
        // The host sends no memory along, because there is no keymap.
        let keymap = Writer::new(id, keyboard_event::KEYMAP)
            .uint(NO_KEYMAP)
            .uint(0);
        self.send(keymap)?;
        if repeats {
            let repeat = Writer::new(id, keyboard_event::REPEAT_INFO)
                .int(REPEAT_RATE)
                .int(REPEAT_DELAY);
            self.send(repeat)?;
        }
        self.server.new_keyboard(self.host, self.client, id)
    }

    fn check_room(&self, kind: fn(Object) -> bool) -> Result {
        match self.server.has_room_for(self.client, kind) {
            true => Ok(()),
            false => self.error(NO_MEMORY, "too many of these"),
        }
    }

    /// Clients can't change how the pointer looks, but the surface they would
    /// use for it must not become a window.
    fn set_cursor(&mut self) -> Result {
        let _serial = self.uint()?;
        match self.object()? {
            None => Ok(()),
            Some(Object::Surface(index)) => {
                let surface = self.surface(index.into());
                match surface.role {
                    Role::None if surface.xdg == 0 => surface.role = Role::Cursor,
                    Role::Cursor => {}
                    _ => return self.error(OTHER_ROLE, "the surface has another role"),
                }
                Ok(())
            }
            Some(_) => self.error(INVALID_OBJECT, "not a surface"),
        }
    }

    // Buffers.

    fn create_pool(&mut self) -> Result {
        let pools = &self.state().pools;
        let Some(free) = pools.iter().position(Option::is_none) else {
            return self.error(NO_MEMORY, "too many pools");
        };
        let id = self.create(Object::Pool(free as u8))?;
        let size = self.int()?;
        let Some((memory, real)) = self.host.take_memory(self.client) else {
            self.state().objects[id as usize] = None;
            return self.error(INVALID_FD, "no memory came along");
        };
        // From here on, the memory is dropped with the client.
        self.state().pools[free] = Some(Pool {
            memory,
            size: real,
            uses: 1,
        });
        match usize::try_from(size) {
            Ok(1..) if size as usize <= real => {
                self.state().pool(free as u8).size = size as usize;
                Ok(())
            }
            _ => self.error(INVALID_FD, "the memory isn't that large"),
        }
    }

    fn resize_pool(&mut self, index: u8) -> Result {
        let size = self.int()?;
        let Pool {
            memory, size: old, ..
        } = *self.state().pool(index);
        match usize::try_from(size) {
            Ok(size) if size >= old && self.host.grow_memory(self.client, memory, size) => {
                self.state().pool(index).size = size;
                Ok(())
            }
            _ => self.error(INVALID_FD, "the memory isn't that large"),
        }
    }

    fn create_buffer(&mut self, pool: u8) -> Result {
        let id = self.uint()?;
        let numbers = [self.int()?, self.int()?, self.int()?, self.int()?];
        let alpha = match self.uint()? {
            format::ARGB => true,
            format::XRGB => false,
            _ => return self.error(INVALID_FORMAT, "unknown format"),
        };
        let size = self.state().pool(pool).size;
        let Some(buffer) = check_buffer(numbers, size) else {
            return self.error(INVALID_STRIDE, "the buffer doesn't fit in the pool");
        };
        let buffer = Buffer {
            id,
            pool,
            alpha,
            ..buffer
        };
        self.create_at(id, Object::Buffer(buffer))?;
        self.state().pool(pool).uses += 1;
        Ok(())
    }

    fn destroy_buffer(&mut self, buffer: Buffer) -> Result {
        // Surfaces can go on showing it, but its id may soon mean another one.
        for surface in self.state().surfaces.iter_mut().flatten() {
            let pending = surface.pending_buffer.iter_mut().flatten();
            for shown in surface.buffer.iter_mut().chain(pending) {
                if shown.id == buffer.id {
                    shown.id = 0;
                }
            }
        }
        self.release_pool(buffer.pool);
        self.delete()
    }

    fn release_pool(&mut self, index: u8) {
        let pool = self.state().pool(index);
        pool.uses -= 1;
        if pool.uses == 0 {
            let memory = pool.memory;
            self.state().pools[usize::from(index)] = None;
            self.host.drop_memory(self.client, memory);
        }
    }

    /// A surface doesn't need a buffer any more.
    fn release_buffer(&mut self, buffer: Buffer) -> Result {
        self.release_pool(buffer.pool);
        let shown = |s: &Surface| s.buffer.is_some_and(|b| b.id == buffer.id);
        let elsewhere = self.state().surfaces.iter().flatten().any(shown);
        match buffer.id {
            0 => Ok(()),
            _ if elsewhere => Ok(()),
            id => self.send(Writer::new(id, buffer_event::RELEASE)),
        }
    }

    // Surfaces.

    fn create_surface(&mut self) -> Result {
        let surfaces = &self.state().surfaces;
        let Some(free) = surfaces.iter().position(Option::is_none) else {
            return self.error(NO_MEMORY, "too many surfaces");
        };
        let id = self.create(Object::Surface(free as u8))?;
        self.state().surfaces[free] = Some(Surface {
            id,
            xdg: 0,
            role: Role::None,
            configure_sent: false,
            configured: false,
            pending_buffer: None,
            pending_damage: None,
            pending_callbacks: List::EMPTY,
            buffer: None,
            callbacks: List::EMPTY,
            x: 0,
            y: 0,
        });
        Ok(())
    }

    fn surface_request(&mut self, index: usize, opcode: u16) -> Result {
        match opcode {
            surface::DESTROY => self.destroy_surface(index),
            surface::ATTACH => self.attach(index),
            surface::DAMAGE | surface::DAMAGE_BUFFER => {
                let [x, y, width, height] = [self.int()?, self.int()?, self.int()?, self.int()?];
                if let Some(area) = Rect::new(x, y, width, height) {
                    let damage = &mut self.surface(index).pending_damage;
                    *damage = Some(damage.map_or(area, |old| old.union(area)));
                }
                Ok(())
            }
            surface::FRAME => {
                let id = self.create(Object::Callback)?;
                match self.surface(index).pending_callbacks.push(id) {
                    true => Ok(()),
                    false => self.error(NO_MEMORY, "too many frame callbacks"),
                }
            }
            surface::SET_OPAQUE_REGION | surface::SET_INPUT_REGION => Ok(()),
            surface::COMMIT => self.commit(index),
            surface::SET_BUFFER_TRANSFORM => match self.int()? {
                0 => Ok(()),
                _ => self.error(INVALID_TRANSFORM, "buffers can't be turned"),
            },
            surface::SET_BUFFER_SCALE => match self.int()? {
                1 => Ok(()),
                _ => self.error(INVALID_SCALE, "the only scale is 1"),
            },
            _ => self.unknown(),
        }
    }

    fn attach(&mut self, index: usize) -> Result {
        let buffer = match self.object()? {
            None => None,
            Some(Object::Buffer(buffer)) => Some(buffer),
            Some(_) => return self.error(INVALID_OBJECT, "not a buffer"),
        };
        if let Some(buffer) = buffer {
            self.state().pool(buffer.pool).uses += 1;
        }
        let old = self.surface(index).pending_buffer.replace(buffer);
        if let Some(Some(old)) = old {
            self.release_pool(old.pool);
        }
        Ok(())
    }

    /// Makes everything that is pending happen at once.
    fn commit(&mut self, index: usize) -> Result {
        let window = self.window(index);
        let surface = self.surface(index);
        let attaches = matches!(surface.pending_buffer, Some(Some(_)));
        if surface.xdg != 0 && attaches && !surface.configured {
            let fault = Fault::Error(surface.xdg, UNCONFIGURED_BUFFER, "wait for the configure");
            return Err(fault);
        }
        if surface.xdg != 0 && surface.role == Role::None {
            return Err(Fault::Error(surface.xdg, NOT_CONSTRUCTED, "it has no role"));
        }
        let role = surface.role;
        let first = !surface.configure_sent;
        let callbacks = core::mem::replace(&mut surface.pending_callbacks, List::EMPTY);
        for callback in callbacks.iter() {
            if !surface.callbacks.push(callback) {
                return self.error(NO_MEMORY, "too many frame callbacks");
            }
        }
        let damage = surface.pending_damage.take();
        let attached = surface.pending_buffer.take();
        let old = surface.buffer;
        let is_toplevel = matches!(role, Role::Toplevel(_));

        if let Some(new) = attached {
            let size = |b: Buffer| (b.width, b.height);
            let same_size = old.map(size) == new.map(size);
            if is_toplevel && old.is_some() && !same_size {
                if new.is_none() {
                    self.server.hide(window);
                } else {
                    self.server.damage_window(window);
                }
            }
            self.surface(index).buffer = new;
            if let Some(old) = old {
                self.release_buffer(old)?;
            }
            if is_toplevel && new.is_some() && old.is_none() {
                self.server.show(window);
                self.enter_output(index)?;
            } else if is_toplevel && !same_size {
                self.server.damage_window(window);
            }
            if new.is_none() {
                // The next buffer needs a configure event again.
                let surface = self.surface(index);
                surface.configured = false;
                surface.configure_sent = false;
                if old.is_some() {
                    return Ok(());
                }
            }
        }
        if let (true, Some(damage), Some(area)) = (is_toplevel, damage, self.server.area(window)) {
            let damage = damage.moved(area.left, area.top);
            if let Some(damage) = damage.and_then(|d| d.intersection(area)) {
                self.server.add_damage(damage);
            }
        }
        match role {
            Role::Toplevel(_) if first => self.server.configure(self.host, window),
            Role::Popup(id) if first => {
                self.surface(index).configure_sent = true;
                self.send(Writer::new(id, popup_event::POPUP_DONE))
            }
            _ => Ok(()),
        }
    }

    /// Tells a new window which screen it's on.
    fn enter_output(&mut self, index: usize) -> Result {
        let surface = self.surface(index).id;
        for id in 0..MAX_OBJECTS as u32 {
            if self.state().get(id) == Some(Object::Output) {
                self.send(Writer::new(surface, surface_event::ENTER).uint(id))?;
            }
        }
        Ok(())
    }

    fn destroy_surface(&mut self, index: usize) -> Result {
        if self.surface(index).xdg != 0 {
            return self.error(DEFUNCT_ROLE, "destroy its role first");
        }
        let surface = *self.surface(index);
        let buffers = [surface.buffer, surface.pending_buffer.flatten()];
        for buffer in buffers.iter().flatten() {
            self.release_pool(buffer.pool);
        }
        let callbacks = surface.callbacks.iter();
        for callback in callbacks.chain(surface.pending_callbacks.iter()) {
            self.server.delete(self.host, self.client, callback)?;
        }
        self.state().surfaces[index] = None;
        self.delete()
    }

    // Windows.

    fn get_xdg_surface(&mut self) -> Result {
        let id = self.uint()?;
        let Some(Object::Surface(index)) = self.object()? else {
            return self.error(INVALID_OBJECT, "not a surface");
        };
        let surface = self.surface(index.into());
        if surface.xdg != 0 || surface.role != Role::None {
            return self.error(OTHER_ROLE, "the surface has another role");
        }
        if surface.buffer.is_some() {
            return Err(Fault::Error(id, UNCONFIGURED_BUFFER, "it has a buffer"));
        }
        surface.xdg = id;
        self.create_at(id, Object::XdgSurface(index)).map(|_| ())
    }

    fn xdg_surface_request(&mut self, index: usize, opcode: u16) -> Result {
        match opcode {
            xdg_surface::DESTROY => {
                if self.surface(index).role != Role::None {
                    return self.error(XDG_DEFUNCT_ROLE, "destroy its role first");
                }
                self.surface(index).xdg = 0;
                self.delete()
            }
            xdg_surface::GET_TOPLEVEL => {
                self.check_new_role(index)?;
                let id = self.create(Object::Toplevel(index as u8))?;
                self.surface(index).role = Role::Toplevel(id);
                Ok(())
            }
            xdg_surface::GET_POPUP => {
                self.check_new_role(index)?;
                let id = self.create(Object::Popup(index as u8))?;
                self.surface(index).role = Role::Popup(id);
                Ok(())
            }
            xdg_surface::SET_WINDOW_GEOMETRY => Ok(()),
            xdg_surface::ACK_CONFIGURE => {
                let serial = self.uint()?;
                let newest = self.state().configure_serial;
                let surface = self.surface(index);
                if !surface.configure_sent || serial > newest {
                    return self.error(INVALID_SERIAL, "no such configure event");
                }
                surface.configured = true;
                Ok(())
            }
            _ => self.unknown(),
        }
    }

    fn check_new_role(&mut self, index: usize) -> Result {
        match self.surface(index).role {
            Role::None => Ok(()),
            _ => self.error(ALREADY_CONSTRUCTED, "it already has a role"),
        }
    }

    /// Destroys a toplevel or a popup. The surface can get a new one.
    fn destroy_role(&mut self, index: usize) -> Result {
        let window = self.window(index);
        let is_toplevel = matches!(self.surface(index).role, Role::Toplevel(_));
        if is_toplevel && self.surface(index).buffer.is_some() {
            self.server.hide(window);
        }
        let surface = self.surface(index);
        surface.role = Role::None;
        surface.configure_sent = false;
        surface.configured = false;
        if let Some(buffer) = surface.buffer.take() {
            self.release_buffer(buffer)?;
        }
        self.delete()
    }

    fn toplevel_request(&mut self, index: usize, opcode: u16) -> Result {
        match opcode {
            toplevel::DESTROY => self.destroy_role(index),
            toplevel::MOVE => {
                let _seat = self.uint()?;
                let serial = self.uint()?;
                let window = self.window(index);
                self.server.start_move(window, serial);
                Ok(())
            }
            // These need an answer, even if nothing changes.
            toplevel::SET_MAXIMIZED
            | toplevel::UNSET_MAXIMIZED
            | toplevel::SET_FULLSCREEN
            | toplevel::UNSET_FULLSCREEN => {
                let window = self.window(index);
                match self.surface(index).configure_sent {
                    true => self.server.configure(self.host, window),
                    // The first commit sends it.
                    false => Ok(()),
                }
            }
            toplevel::SET_PARENT
            | toplevel::SET_TITLE
            | toplevel::SET_APP_ID
            | toplevel::SHOW_WINDOW_MENU
            | toplevel::RESIZE
            | toplevel::SET_MAX_SIZE
            | toplevel::SET_MIN_SIZE
            | toplevel::SET_MINIMIZED => Ok(()),
            _ => self.unknown(),
        }
    }
}

/// Checks that a buffer lies inside its pool.
fn check_buffer([offset, width, height, stride]: [i32; 4], size: usize) -> Option<Buffer> {
    let side = 1..=MAX_SIDE;
    if !side.contains(&width) || !side.contains(&height) {
        return None;
    }
    let offset = usize::try_from(offset).ok()?;
    let stride = usize::try_from(stride).ok()?;
    let row = width as usize * 4;
    if stride < row || !stride.is_multiple_of(4) || !offset.is_multiple_of(4) {
        return None;
    }
    let end = stride
        .checked_mul(height as usize - 1)?
        .checked_add(row)?
        .checked_add(offset)?;
    (end <= size).then_some(Buffer {
        id: 0,
        pool: 0,
        offset,
        stride,
        width,
        height,
        alpha: false,
    })
}
