//! The compositor. Clients are numbers that the host picks, below
//! [`MAX_CLIENTS`].
//!
//! It never trusts a client: a message that breaks the rules gets that client
//! an error, and then it's gone.

mod input;
mod paint;
mod requests;
#[cfg(test)]
mod tests;

use crate::{geometry::Rect, list::List};
use input::Input;
use wayland::{
    protocol::{DISPLAY, display_event, toplevel_event, xdg_surface_event},
    wire::Writer,
};

pub const MAX_CLIENTS: usize = 8;
/// Of each client.
const MAX_OBJECTS: usize = 256;
const MAX_SURFACES: usize = 16;
const MAX_POOLS: usize = 16;
/// Frame callbacks of one surface.
const MAX_CALLBACKS: usize = 4;
const MAX_WINDOWS: usize = MAX_CLIENTS * MAX_SURFACES;
/// The widest screen that works, in pixels.
pub const MAX_WIDTH: usize = 4096;

/// Every feature that the compositor announces, with its version.
const GLOBALS: [(&str, u32); 5] = [
    ("wl_compositor", 4),
    ("wl_shm", 1),
    ("wl_seat", 5),
    ("wl_output", 2),
    ("xdg_wm_base", 1),
];

/// What the compositor needs from the system it runs on.
pub trait Host {
    /// Queues an event, and returns whether there was room. After `false`, the
    /// client is dropped.
    fn send(&mut self, client: usize, message: &[u32]) -> bool;

    /// The next piece of memory that the client sent for a pool: any number that
    /// stands for it, and its size in bytes.
    fn take_memory(&mut self, client: usize) -> Option<(u32, usize)>;

    /// Makes at least this many bytes of the memory available, and returns
    /// whether it is that large. It never gets smaller.
    fn grow_memory(&mut self, client: usize, memory: u32, size: usize) -> bool;

    /// The memory isn't needed any more.
    fn drop_memory(&mut self, client: usize, memory: u32);

    /// Copies pixels out of a client's memory. The offset is in bytes, a
    /// multiple of 4, and everything is inside the memory.
    fn read(&self, client: usize, memory: u32, offset: usize, pixels: &mut [u32]);

    /// Puts pixels in one of the pictures, all in one row.
    fn draw(&mut self, picture: usize, x: usize, y: usize, pixels: &[u32]);

    /// Shows a picture that is finished.
    fn show(&mut self, picture: usize);
}

/// The client is gone, and so is everything that it had.
#[derive(Debug, PartialEq, Eq)]
pub struct Dropped;

/// Why a client has to go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    /// It broke the protocol: which object it was, and the error code.
    Error(u32, u32, &'static str),
    /// It doesn't read its events.
    Full,
}

type Result<T = ()> = core::result::Result<T, Fault>;

/// Memory that buffers are in.
#[derive(Clone, Copy)]
struct Pool {
    memory: u32,
    size: usize,
    /// How many objects and surfaces need it.
    uses: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Buffer {
    /// Zero after the client destroyed it. A surface can still show it.
    id: u32,
    pool: u8,
    /// In bytes, like the stride.
    offset: usize,
    stride: usize,
    width: i32,
    height: i32,
    /// Whether the top byte of each pixel says how solid it is.
    alpha: bool,
}

/// What an id stands for. The numbers say which surface or pool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Object {
    Display,
    Registry,
    Callback,
    Compositor,
    Shm,
    Pool(u8),
    Buffer(Buffer),
    Region,
    Surface(u8),
    /// With its version, because old clients don't know all events.
    Seat(u32),
    /// Whether it knows the event that ends a group.
    Pointer(bool),
    Keyboard,
    Output,
    WmBase,
    Positioner,
    XdgSurface(u8),
    Toplevel(u8),
    Popup(u8),
}

/// What a surface is for. The numbers are ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    None,
    Cursor,
    Toplevel(u32),
    Popup(u32),
}

#[derive(Clone, Copy)]
struct Surface {
    id: u32,
    /// The id of its xdg_surface, or zero.
    xdg: u32,
    role: Role,
    /// The first commit asks for a configure event, and only after that one is
    /// acknowledged may there be a buffer.
    configure_sent: bool,
    configured: bool,
    /// The buffer and damage from the next commit on.
    pending_buffer: Option<Option<Buffer>>,
    pending_damage: Option<Rect>,
    pending_callbacks: List<u32, MAX_CALLBACKS>,
    buffer: Option<Buffer>,
    callbacks: List<u32, MAX_CALLBACKS>,
    x: i32,
    y: i32,
}

struct Client {
    objects: [Option<Object>; MAX_OBJECTS],
    surfaces: [Option<Surface>; MAX_SURFACES],
    pools: [Option<Pool>; MAX_POOLS],
    /// The last configure event.
    configure_serial: u32,
}

/// A surface that is on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Window {
    client: usize,
    surface: usize,
}

pub struct Server {
    width: i32,
    height: i32,
    clients: [Option<Client>; MAX_CLIENTS],
    /// The topmost is the last.
    windows: List<Window, MAX_WINDOWS>,
    /// Decides where the next window goes.
    placed: i32,
    serial: u32,
    input: Input,
    /// What to draw again in each picture. Only the first `pictures` count.
    damage: [Damage; MAX_PICTURES],
    pictures: usize,
    /// Where the next frame goes.
    picture: usize,
    /// Whether something is different since the last frame.
    changed: bool,
}

type Damage = List<Rect, 8>;

/// Frames take turns between this many pictures. The more there are, the longer
/// one stays as it is after another replaced it, and QEMU may still be reading it
/// for up to one refresh.
pub const MAX_PICTURES: usize = 4;

impl Server {
    /// For a screen of this size, in pixels.
    pub const fn new(width: usize, height: usize) -> Self {
        let (width, height) = check_size(width, height);
        Self {
            width,
            height,
            clients: [const { None }; MAX_CLIENTS],
            windows: List::EMPTY,
            placed: 0,
            serial: 0,
            input: Input::new(width / 2, height / 2),
            damage: [List::EMPTY; MAX_PICTURES],
            pictures: 1,
            picture: 0,
            changed: false,
        }
    }

    /// The width and height of the screen.
    pub fn size(&self) -> (i32, i32) {
        (self.width, self.height)
    }

    /// Changes the size of the screen, and how many pictures there are, before
    /// the first client connects. With only one, people can see it being drawn.
    pub fn resize(&mut self, width: usize, height: usize, pictures: usize) {
        assert!(self.clients.iter().all(Option::is_none));
        assert!((1..=MAX_PICTURES).contains(&pictures));
        // The first one may be on the screen already.
        (self.pictures, self.picture) = (pictures, pictures - 1);
        let (width, height) = check_size(width, height);
        (self.width, self.height) = (width, height);
        self.input = Input::new(width / 2, height / 2);
        self.redraw();
    }

    /// Draws the whole screen again with the next frame. The first one needs this.
    pub fn redraw(&mut self) {
        self.add_damage(self.screen());
    }

    fn screen(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height).expect("the screen isn't empty")
    }

    /// Adds a client under a number that no other one has right now.
    pub fn connect(&mut self, client: usize) {
        assert!(!self.is_connected(client));
        let mut objects = [None; MAX_OBJECTS];
        objects[DISPLAY as usize] = Some(Object::Display);
        self.clients[client] = Some(Client {
            objects,
            surfaces: [None; MAX_SURFACES],
            pools: [None; MAX_POOLS],
            configure_serial: 0,
        });
    }

    /// Removes a client, whose windows disappear.
    pub fn disconnect(&mut self, host: &mut impl Host, client: usize) {
        for surface in 0..MAX_SURFACES {
            let window = Window { client, surface };
            if self.windows.iter().any(|other| other == window) {
                self.damage_window(window);
                self.windows.remove(window);
            }
        }
        self.input.forget(client);
        if let Some(gone) = self.clients[client].take() {
            for pool in gone.pools.iter().flatten() {
                host.drop_memory(client, pool.memory);
            }
        }
        self.settle(host);
    }

    /// Handles one whole message from a client. Other clients can be dropped
    /// too, when it turns out that they don't read their events.
    pub fn receive(
        &mut self,
        host: &mut impl Host,
        client: usize,
        message: &[u32],
    ) -> core::result::Result<(), Dropped> {
        if !self.is_connected(client) {
            return Err(Dropped);
        }
        let result = self.request(host, client, message);
        if let Err(fault) = result {
            self.drop_client(host, client, fault);
        }
        self.settle(host);
        match self.clients[client] {
            Some(_) => Ok(()),
            None => Err(Dropped),
        }
    }

    pub fn is_connected(&self, client: usize) -> bool {
        self.clients[client].is_some()
    }

    fn drop_client(&mut self, host: &mut impl Host, client: usize, fault: Fault) {
        if let Fault::Error(object, code, text) = fault {
            let mut error = Writer::new(DISPLAY, display_event::ERROR)
                .uint(object)
                .uint(code)
                .string(text);
            // It's dropped either way.
            host.send(client, error.finish());
        }
        // The input can't point to it any more when `settle` runs again.
        self.disconnect(host, client);
    }

    /// Tells clients about a new focus. A client that doesn't read that is
    /// dropped too, which can change the focus again.
    fn settle(&mut self, host: &mut impl Host) {
        while let Err((client, fault)) = self.update_focus(host) {
            self.drop_client(host, client, fault);
        }
    }

    fn client(&mut self, client: usize) -> &mut Client {
        self.clients[client].as_mut().expect("it's connected")
    }

    fn surface(&self, window: Window) -> &Surface {
        self.clients[window.client]
            .as_ref()
            .and_then(|client| client.surfaces[window.surface].as_ref())
            .expect("windows have surfaces")
    }

    fn surface_mut(&mut self, window: Window) -> &mut Surface {
        self.client(window.client).surfaces[window.surface]
            .as_mut()
            .expect("windows have surfaces")
    }

    fn next_serial(&mut self) -> u32 {
        self.serial = self.serial.wrapping_add(1);
        self.serial
    }

    /// Where a window is on the screen.
    fn area(&self, window: Window) -> Option<Rect> {
        let surface = self.surface(window);
        let buffer = surface.buffer?;
        Rect::new(surface.x, surface.y, buffer.width, buffer.height)
    }

    fn damage_window(&mut self, window: Window) {
        if let Some(area) = self.area(window) {
            self.add_damage(area);
        }
    }

    fn add_damage(&mut self, area: Rect) {
        let Some(area) = area.intersection(self.screen()) else {
            return;
        };
        for damage in &mut self.damage[..self.pictures] {
            add(damage, area);
        }
        self.changed = true;
    }

    /// Asks a window to draw itself for its new state. It picks its own size.
    fn configure(&mut self, host: &mut impl Host, window: Window) -> Result {
        let Role::Toplevel(toplevel) = self.surface(window).role else {
            return Ok(());
        };
        let active = self.input.keyboard_focus() == Some(window);
        let states = active.then_some(wayland::protocol::state::ACTIVATED);
        let serial = self.next_serial();
        self.client(window.client).configure_serial = serial;
        let surface = self.surface_mut(window);
        surface.configure_sent = true;
        let xdg = surface.xdg;
        let mut event = Writer::new(toplevel, toplevel_event::CONFIGURE)
            .int(0)
            .int(0)
            .array(states.into_iter());
        send(host, window.client, &mut event)?;
        let mut event = Writer::new(xdg, xdg_surface_event::CONFIGURE).uint(serial);
        send(host, window.client, &mut event)
    }
}

const fn check_size(width: usize, height: usize) -> (i32, i32) {
    assert!(width > 0 && width <= MAX_WIDTH && height > 0 && height <= MAX_WIDTH);
    (width as i32, height as i32)
}

fn send(host: &mut impl Host, client: usize, event: &mut Writer) -> Result {
    match host.send(client, event.finish()) {
        true => Ok(()),
        false => Err(Fault::Full),
    }
}

/// Joins areas where that means less drawing than both on their own.
fn add(damage: &mut Damage, mut area: Rect) {
    let worth_it = |old: &Rect, area: Rect| old.union(area).size() <= old.size() + area.size();
    loop {
        let found = damage.iter().find(|old| worth_it(old, area));
        let Some(old) = found else {
            break;
        };
        damage.remove(old);
        area = area.union(old);
    }
    if !damage.push(area) {
        let everything = damage.iter().fold(area, Rect::union);
        *damage = List::EMPTY;
        damage.push(everything);
    }
}
