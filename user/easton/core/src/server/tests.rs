use super::*;
use std::collections::HashMap;
use wayland::{
    protocol::*,
    wire::{HEADER, Header, Reader},
};

const WIDTH: usize = 200;
const HEIGHT: usize = 100;
const BACKGROUND: u32 = 0x2b_3a_4a;

/// A screen, and clients whose memory is always there.
struct Fake {
    pictures: [Vec<u32>; MAX_PICTURES],
    /// The picture that people see.
    shown: usize,
    /// Whether there are others.
    alternatives: bool,
    memory: HashMap<(usize, u32), Vec<u32>>,
    queued: HashMap<usize, Vec<u32>>,
    events: Vec<(usize, Vec<u32>)>,
    /// A client that stopped reading.
    stuck: Option<usize>,
}

impl Fake {
    fn new() -> Self {
        Self {
            pictures: std::array::from_fn(|_| vec![0; WIDTH * HEIGHT]),
            shown: 0,
            alternatives: true,
            memory: HashMap::new(),
            queued: HashMap::new(),
            events: Vec::new(),
            stuck: None,
        }
    }

    /// Takes the events that a client got, as object, opcode and arguments.
    fn events(&mut self, client: usize) -> Vec<(u32, u16, Vec<u32>)> {
        let all = std::mem::take(&mut self.events);
        let (own, rest) = all.into_iter().partition(|(to, _)| *to == client);
        self.events = rest;
        let own: Vec<(usize, Vec<u32>)> = own;
        own.into_iter()
            .map(|(_, words)| {
                let header = Header::read([words[0], words[1]]).unwrap();
                assert_eq!(header.length, words.len());
                (header.object, header.opcode, words[HEADER..].to_vec())
            })
            .collect()
    }

    fn pixel(&self, x: usize, y: usize) -> u32 {
        self.pictures[self.shown][y * WIDTH + x] & 0xff_ff_ff
    }
}

impl Host for Fake {
    fn send(&mut self, client: usize, message: &[u32]) -> bool {
        self.events.push((client, message.to_vec()));
        self.stuck != Some(client)
    }

    fn take_memory(&mut self, client: usize) -> Option<(u32, usize)> {
        let words = self.queued.remove(&client)?;
        let size = words.len() * 4;
        let number = (0..).find(|n| !self.memory.contains_key(&(client, *n)))?;
        self.memory.insert((client, number), words);
        Some((number, size))
    }

    fn grow_memory(&mut self, client: usize, memory: u32, size: usize) -> bool {
        self.memory[&(client, memory)].len() * 4 >= size
    }

    fn drop_memory(&mut self, client: usize, memory: u32) {
        assert!(self.memory.remove(&(client, memory)).is_some());
    }

    fn read(&self, client: usize, memory: u32, offset: usize, pixels: &mut [u32]) {
        assert!(offset.is_multiple_of(4));
        let words = &self.memory[&(client, memory)][offset / 4..];
        pixels.copy_from_slice(&words[..pixels.len()]);
    }

    fn draw(&mut self, picture: usize, x: usize, y: usize, pixels: &[u32]) {
        assert!(x + pixels.len() <= WIDTH);
        let visible = picture == self.shown && self.alternatives;
        assert!(!visible, "people would see it being drawn");
        self.pictures[picture][y * WIDTH + x..][..pixels.len()].copy_from_slice(pixels);
    }

    fn show(&mut self, picture: usize) {
        self.shown = picture;
    }
}

struct Test {
    server: Server,
    host: Fake,
}

// The ids that `Test::client` uses.
const REGISTRY: u32 = 2;
const COMPOSITOR: u32 = 3;
const SHM: u32 = 4;
const SEAT: u32 = 5;
const WM_BASE: u32 = 6;
const KEYBOARD: u32 = 7;
const POINTER: u32 = 8;
const SURFACE: u32 = 10;
const XDG_SURFACE: u32 = 11;
const TOPLEVEL: u32 = 12;
const POOL: u32 = 13;
const BUFFER: u32 = 14;

impl Test {
    fn new() -> Self {
        Self::with_pictures(MAX_PICTURES)
    }

    fn with_pictures(pictures: usize) -> Self {
        let mut server = Server::new(WIDTH, HEIGHT);
        server.resize(WIDTH, HEIGHT, pictures);
        let mut host = Fake::new();
        host.alternatives = pictures > 1;
        Self { server, host }
    }

    fn try_send(
        &mut self,
        client: usize,
        id: u32,
        opcode: u16,
        words: &[u32],
    ) -> core::result::Result<(), Dropped> {
        let mut message = words
            .iter()
            .fold(Writer::new(id, opcode), |message, word| message.uint(*word));
        self.server
            .receive(&mut self.host, client, message.finish())
    }

    fn send(&mut self, client: usize, id: u32, opcode: u16, words: &[u32]) {
        let result = self.try_send(client, id, opcode, words);
        assert_eq!(result, Ok(()), "{:x?}", self.host.events.last());
    }

    /// Sends a request that must get the client dropped, with this error.
    fn fails(&mut self, client: usize, id: u32, opcode: u16, words: &[u32], error: (u32, u32)) {
        assert_eq!(self.try_send(client, id, opcode, words), Err(Dropped));
        let events = self.host.events(client);
        let (object, event, words) = events.last().unwrap();
        assert_eq!((*object, *event), (DISPLAY, display_event::ERROR));
        assert_eq!((words[0], words[1]), error);
        assert!(!self.host.memory.keys().any(|(owner, _)| *owner == client));
    }

    fn bind(&mut self, client: usize, interface: &str, version: u32, id: u32) {
        let name = GLOBALS.iter().position(|(n, _)| *n == interface).unwrap() as u32 + 1;
        let mut message = Writer::new(REGISTRY, registry::BIND)
            .uint(name)
            .string(interface)
            .uint(version)
            .uint(id);
        let result = self
            .server
            .receive(&mut self.host, client, message.finish());
        assert_eq!(result, Ok(()));
    }

    fn client(&mut self) -> usize {
        let is_free = |client: &usize| !self.server.is_connected(*client);
        let client = (0..MAX_CLIENTS).find(is_free).unwrap();
        self.server.connect(client);
        self.send(client, DISPLAY, display::GET_REGISTRY, &[REGISTRY]);
        self.bind(client, "wl_compositor", 4, COMPOSITOR);
        self.bind(client, "wl_shm", 1, SHM);
        self.bind(client, "wl_seat", 5, SEAT);
        self.bind(client, "xdg_wm_base", 1, WM_BASE);
        self.send(client, SEAT, seat::GET_KEYBOARD, &[KEYBOARD]);
        self.send(client, SEAT, seat::GET_POINTER, &[POINTER]);
        client
    }

    fn pool(&mut self, client: usize, id: u32, pixels: Vec<u32>) {
        let size = pixels.len() as u32 * 4;
        self.host.queued.insert(client, pixels);
        self.send(client, SHM, shm::CREATE_POOL, &[id, size]);
    }

    fn buffer(&mut self, client: usize, id: u32, (width, height): (u32, u32), format: u32) {
        let words = [id, 0, width, height, width * 4, format];
        self.send(client, POOL, shm_pool::CREATE_BUFFER, &words);
    }

    /// Everything up to the acknowledged configure event.
    fn toplevel(&mut self, client: usize) {
        self.send(client, COMPOSITOR, compositor::CREATE_SURFACE, &[SURFACE]);
        let words = [XDG_SURFACE, SURFACE];
        self.send(client, WM_BASE, wm_base::GET_XDG_SURFACE, &words);
        self.send(client, XDG_SURFACE, xdg_surface::GET_TOPLEVEL, &[TOPLEVEL]);
        self.host.events(client);
        self.send(client, SURFACE, surface::COMMIT, &[]);
        self.acknowledge(client);
    }

    fn acknowledge(&mut self, client: usize) {
        let events = self.host.events(client);
        let is_configure = |e: &&(u32, u16, Vec<u32>)| (e.0, e.1) == (XDG_SURFACE, 0);
        let serial = events
            .iter()
            .rfind(is_configure)
            .expect("it's configured")
            .2[0];
        self.send(client, XDG_SURFACE, xdg_surface::ACK_CONFIGURE, &[serial]);
    }

    fn show(&mut self, client: usize, buffer: u32) {
        self.send(client, SURFACE, surface::ATTACH, &[buffer, 0, 0]);
        self.send(client, SURFACE, surface::DAMAGE, &[0, 0, 1000, 1000]);
        self.send(client, SURFACE, surface::COMMIT, &[]);
    }

    /// A client with a window in one color.
    fn window(&mut self, size: (u32, u32), color: u32) -> usize {
        let client = self.client();
        self.toplevel(client);
        self.pool(client, POOL, vec![color; (size.0 * size.1) as usize]);
        self.buffer(client, BUFFER, size, format::XRGB);
        self.show(client, BUFFER);
        self.server.frame(&mut self.host, 0);
        client
    }

    fn move_to(&mut self, x: i32, y: i32) {
        let (old_x, old_y) = self.server.input.position();
        self.server.motion(&mut self.host, 0, x - old_x, y - old_y);
    }

    fn click(&mut self, down: bool) {
        self.server.button(&mut self.host, 0, button::LEFT, down);
    }

    fn position(&self, client: usize) -> (i32, i32) {
        let window = Window { client, surface: 0 };
        let area = self.server.area(window).unwrap();
        (area.left, area.top)
    }

    fn color_at(&mut self, x: i32, y: i32) -> u32 {
        self.server.frame(&mut self.host, 0);
        self.host.pixel(x as usize, y as usize)
    }
}

impl Test {
    /// Checks that the last frame looks as if all of it was drawn again.
    fn check_picture(&mut self) {
        self.server.frame(&mut self.host, 0);
        let picture = self.host.pictures[self.host.shown].clone();
        self.server.redraw();
        self.server.frame(&mut self.host, 0);
        assert!(picture == self.host.pictures[self.host.shown]);
    }
}

/// Pictures take turns, so each has to catch up on what it missed.
#[test]
fn pictures_miss_nothing() {
    let mut test = Test::new();
    let client = test.window((50, 20), 1);
    test.window((30, 30), 2);
    let (x, y) = test.position(client);
    for step in 0..42 {
        if step == 10 {
            test.move_to(x + 1, y + 1);
            test.click(true);
            let serial = test.server.input.press_serial;
            test.send(client, TOPLEVEL, toplevel::MOVE, &[SEAT, serial]);
        }
        test.server
            .motion(&mut test.host, 0, 7 * (step % 5 - 2), step % 3 - 1);
        test.server.frame(&mut test.host, 0);
        // Not every time, because the check itself draws everything.
        if step % 9 == 8 {
            test.check_picture();
        }
    }
    assert_ne!(test.position(client), (x, y));
}

fn keys(events: &[(u32, u16, Vec<u32>)]) -> Vec<(u32, u32)> {
    let keys = events
        .iter()
        .filter(|e| (e.0, e.1) == (KEYBOARD, keyboard_event::KEY));
    keys.map(|e| (e.2[2], e.2[3])).collect()
}

#[test]
fn announces_everything() {
    let mut test = Test::new();
    let client = 3;
    test.server.connect(client);
    test.send(client, DISPLAY, display::GET_REGISTRY, &[REGISTRY]);
    test.send(client, DISPLAY, display::SYNC, &[3]);
    let events = test.host.events(client);
    for ((_, event, words), (name, version)) in events.iter().zip(GLOBALS) {
        assert_eq!(*event, registry_event::GLOBAL);
        assert!(Reader(&words[1..]).string().unwrap().is(name));
        assert_eq!(words.last(), Some(&version));
    }
    let end = &events[GLOBALS.len()..];
    assert_eq!((end[0].0, end[0].1), (3, callback_event::DONE));
    assert_eq!(end[1], (DISPLAY, display_event::DELETE_ID, vec![3]));
    // So the id is free again.
    test.send(client, DISPLAY, display::SYNC, &[3]);
}

#[test]
fn shows_a_window() {
    let mut test = Test::new();
    let client = test.window((50, 20), 0xaa_bb_cc);
    let (x, y) = test.position(client);
    assert_eq!(test.color_at(x, y), 0xaa_bb_cc);
    assert_eq!(test.color_at(x + 49, y + 19), 0xaa_bb_cc);
    assert_eq!(test.color_at(x + 50, y), BACKGROUND);
    assert_eq!(test.color_at(x - 1, y), BACKGROUND);

    test.send(client, TOPLEVEL, toplevel::DESTROY, &[]);
    assert_eq!(test.color_at(x, y), BACKGROUND);
}

#[test]
fn only_draws_what_is_damaged() {
    // Others would have to catch up first.
    let mut test = Test::with_pictures(1);
    let client = test.window((50, 20), 1);
    let (x, y) = test.position(client);
    assert!(!test.server.needs_frame());
    test.host.memory.values_mut().next().unwrap().fill(2);
    test.send(client, SURFACE, surface::ATTACH, &[BUFFER, 0, 0]);
    test.send(client, SURFACE, surface::DAMAGE, &[10, 0, 5, 5]);
    assert!(!test.server.needs_frame());
    test.send(client, SURFACE, surface::COMMIT, &[]);
    assert!(test.server.needs_frame());
    assert_eq!(test.color_at(x + 10, y), 2);
    assert_eq!(test.color_at(x + 14, y + 4), 2);
    assert_eq!(test.color_at(x + 9, y), 1);
    assert_eq!(test.color_at(x + 15, y), 1);
}

#[test]
fn mixes_colors() {
    let mut test = Test::new();
    let client = test.client();
    test.toplevel(client);
    // Half of a white pixel, nothing at all, and a solid one.
    test.pool(client, POOL, vec![0x8080_8080, 0, 0xff00_00ff]);
    test.buffer(client, BUFFER, (3, 1), format::ARGB);
    test.show(client, BUFFER);
    let (x, y) = test.position(client);
    assert_eq!(test.color_at(x, y), 0x95_9c_a4);
    assert_eq!(test.color_at(x + 1, y), BACKGROUND);
    assert_eq!(test.color_at(x + 2, y), 0x00_00_ff);
}

#[test]
fn tells_when_a_buffer_is_free() {
    let mut test = Test::new();
    let client = test.window((10, 10), 1);
    test.buffer(client, 20, (10, 10), format::XRGB);
    test.host.events(client);
    let release = |id| (id, buffer_event::RELEASE, vec![]);

    test.show(client, 20);
    assert_eq!(test.host.events(client), [release(BUFFER)]);
    // Showing the same one again doesn't free it.
    test.show(client, 20);
    assert_eq!(test.host.events(client), []);
    test.show(client, BUFFER);
    assert_eq!(test.host.events(client), [release(20)]);

    // The window stays, even without its buffer and pool objects.
    test.send(client, BUFFER, buffer::DESTROY, &[]);
    test.send(client, 20, buffer::DESTROY, &[]);
    test.send(client, POOL, shm_pool::DESTROY, &[]);
    let (x, y) = test.position(client);
    test.server.redraw();
    assert_eq!(test.color_at(x, y), 1);
    assert_eq!(test.host.memory.len(), 1);
    test.host.events(client);
    test.send(client, SURFACE, surface::ATTACH, &[0, 0, 0]);
    test.send(client, SURFACE, surface::COMMIT, &[]);
    assert!(test.host.memory.is_empty());
    assert_eq!(test.color_at(x, y), BACKGROUND);
}

#[test]
fn frame_callbacks_come_after_drawing() {
    let mut test = Test::new();
    let client = test.window((10, 10), 1);
    test.send(client, SURFACE, surface::FRAME, &[30]);
    test.server.frame(&mut test.host, 1);
    test.host.events(client);
    test.send(client, SURFACE, surface::COMMIT, &[]);
    assert_eq!(test.host.events(client), []);
    assert!(test.server.needs_frame());
    test.server.frame(&mut test.host, 77);
    let expected = [
        (30, callback_event::DONE, vec![77]),
        (DISPLAY, display_event::DELETE_ID, vec![30]),
    ];
    assert_eq!(test.host.events(client), expected);
    assert!(!test.server.needs_frame());
}

#[test]
fn keys_only_go_to_the_window_on_top() {
    let mut test = Test::new();
    let first = test.window((30, 30), 1);
    let second = test.window((30, 30), 2);
    test.host.events.clear();

    test.server.key(&mut test.host, 0, 30, true);
    test.server.key(&mut test.host, 0, 30, true);
    test.server.key(&mut test.host, 0, 30, false);
    assert_eq!(test.host.events(first), []);
    assert_eq!(keys(&test.host.events(second)), [(30, 1), (30, 0)]);

    // A click changes that.
    let (x, y) = test.position(first);
    test.move_to(x + 1, y + 1);
    test.click(true);
    test.click(false);
    test.host.events.clear();
    test.server.key(&mut test.host, 0, 31, true);
    assert_eq!(test.host.events(second), []);
    assert_eq!(keys(&test.host.events(first)), [(31, 1)]);

    // And so do alt and tab.
    test.server.key(&mut test.host, 0, 56, true);
    test.server.key(&mut test.host, 0, 15, true);
    test.host.events.clear();
    test.server.key(&mut test.host, 0, 32, true);
    assert_eq!(test.host.events(first), []);
    assert_eq!(keys(&test.host.events(second)), [(32, 1)]);

    // When it's gone, the other one is back.
    test.server.disconnect(&mut test.host, second);
    test.host.events.clear();
    test.server.key(&mut test.host, 0, 33, true);
    assert_eq!(keys(&test.host.events(first)), [(33, 1)]);
}

#[test]
fn tells_which_modifiers_are_down() {
    let mut test = Test::new();
    let client = test.window((30, 30), 1);
    let mut modifiers = |key, down| {
        test.host.events.clear();
        test.server.key(&mut test.host, 0, key, down);
        let event = test.host.events(client).pop().unwrap();
        assert_eq!((event.0, event.1), (KEYBOARD, keyboard_event::MODIFIERS));
        (event.2[1], event.2[3])
    };
    assert_eq!(modifiers(42, true), (modifier::SHIFT, 0));
    let both = modifier::SHIFT | modifier::CONTROL;
    assert_eq!(modifiers(97, true), (both, 0));
    assert_eq!(modifiers(42, false), (modifier::CONTROL, 0));
    assert_eq!(
        modifiers(58, true),
        (modifier::CONTROL, modifier::CAPS_LOCK)
    );
}

#[test]
fn the_pointer_stays_with_its_window_while_a_button_is_down() {
    let mut test = Test::new();
    let client = test.window((30, 30), 1);
    let (x, y) = test.position(client);
    test.move_to(0, 0);
    test.host.events(client);
    test.move_to(x + 3, y + 4);
    let events = test.host.events(client);
    assert_eq!((events[0].0, events[0].1), (POINTER, pointer_event::ENTER));
    assert_eq!(events[0].2[1..], [SURFACE, 3 << 8, 4 << 8]);
    assert_eq!((events[1].0, events[1].1), (POINTER, pointer_event::FRAME));

    let count = |events: &[(u32, u16, Vec<u32>)], opcode| {
        let matches = |e: &&(u32, u16, Vec<u32>)| (e.0, e.1) == (POINTER, opcode);
        events.iter().filter(matches).count()
    };
    test.click(true);
    test.move_to(0, 0);
    let events = test.host.events(client);
    assert_eq!(count(&events, pointer_event::BUTTON), 1);
    assert_eq!(count(&events, pointer_event::LEAVE), 0);
    test.click(false);
    assert_eq!(count(&test.host.events(client), pointer_event::LEAVE), 1);
}

#[test]
fn windows_can_be_moved() {
    let mut test = Test::new();
    let client = test.window((30, 30), 1);
    let (x, y) = test.position(client);
    test.move_to(x + 5, y + 5);
    // Without a button, nothing happens.
    test.send(client, TOPLEVEL, toplevel::MOVE, &[SEAT, 0]);
    test.move_to(x + 6, y + 5);
    assert_eq!(test.position(client), (x, y));

    test.host.events(client);
    test.click(true);
    let events = test.host.events(client);
    let is_button = |e: &&(u32, u16, Vec<u32>)| (e.0, e.1) == (POINTER, pointer_event::BUTTON);
    let serial = events.iter().find(is_button).unwrap().2[0];
    test.send(client, TOPLEVEL, toplevel::MOVE, &[SEAT, serial]);
    test.move_to(x + 26, y + 3);
    assert_eq!(test.position(client), (x + 20, y - 2));
    assert_eq!(test.color_at(x, y), BACKGROUND);
    assert_eq!(test.color_at(x + 49, y), 1);
    test.click(false);
    test.move_to(0, 0);
    assert_eq!(test.position(client), (x + 20, y - 2));
}

#[test]
fn a_new_window_takes_the_first_free_place() {
    let mut test = Test::new();
    let first = test.window((10, 10), 0);
    let second = test.window((10, 10), 0);
    let (place, next) = (test.position(first), test.position(second));
    assert_ne!(place, next);
    test.server.disconnect(&mut test.host, first);
    let third = test.window((10, 10), 0);
    assert_eq!(test.position(third), place);
    let fourth = test.window((10, 10), 0);
    assert!(![place, next].contains(&test.position(fourth)));
}

#[test]
fn drops_clients_that_break_the_rules() {
    // Before the first configure event is acknowledged, there is no buffer.
    let mut test = Test::new();
    let client = test.client();
    test.pool(client, POOL, vec![0; 100]);
    test.buffer(client, BUFFER, (10, 10), format::XRGB);
    test.send(client, COMPOSITOR, compositor::CREATE_SURFACE, &[SURFACE]);
    let words = [XDG_SURFACE, SURFACE];
    test.send(client, WM_BASE, wm_base::GET_XDG_SURFACE, &words);
    test.send(client, XDG_SURFACE, xdg_surface::GET_TOPLEVEL, &[TOPLEVEL]);
    test.send(client, SURFACE, surface::ATTACH, &[BUFFER, 0, 0]);
    test.fails(client, SURFACE, surface::COMMIT, &[], (XDG_SURFACE, 3));

    let client = test.client();
    test.toplevel(client);
    test.fails(client, SURFACE, surface::DESTROY, &[], (SURFACE, 4));

    let client = test.client();
    test.fails(client, 99, 0, &[], (DISPLAY, 0));
    let client = test.client();
    test.fails(client, SHM, 5, &[], (SHM, 1));
    let client = test.client();
    test.fails(client, SHM, shm::CREATE_POOL, &[POOL, 4], (SHM, 2));
    let client = test.client();
    test.fails(client, DISPLAY, display::SYNC, &[SHM], (DISPLAY, 0));
    let client = test.client();
    test.fails(client, DISPLAY, display::SYNC, &[256], (DISPLAY, 2));
}

#[test]
fn buffers_stay_inside_their_pool() {
    let good = [0, 10, 10, 40, 1];
    let huge = i32::MAX as u32;
    let bad = [
        [4, 10, 10, 40, 1],
        [0, 11, 10, 44, 1],
        [0, 10, 11, 40, 1],
        [0, 10, 10, 36, 1],
        [0, 0, 10, 40, 1],
        [0, 10, u32::MAX, 40, 1],
        [u32::MAX, 10, 10, 40, 1],
        [huge - 3, huge, huge, huge - 3, 1],
        [2, 1, 1, 4, 1],
        [0, 1, 1, 5, 1],
    ];
    for words in bad {
        let mut test = Test::new();
        let client = test.client();
        test.pool(client, POOL, vec![0; 100]);
        let words = [&[BUFFER][..], &words].concat();
        test.fails(client, POOL, shm_pool::CREATE_BUFFER, &words, (POOL, 1));
    }
    let mut test = Test::new();
    let client = test.client();
    test.pool(client, POOL, vec![0; 100]);
    let words = [&[BUFFER][..], &good].concat();
    test.send(client, POOL, shm_pool::CREATE_BUFFER, &words);
}

#[test]
fn pools_grow_up_to_the_size_of_their_memory() {
    let mut test = Test::new();
    let client = test.client();
    test.host.queued.insert(client, vec![0; 100]);
    test.send(client, SHM, shm::CREATE_POOL, &[POOL, 40]);
    test.send(client, POOL, shm_pool::RESIZE, &[400]);
    test.buffer(client, BUFFER, (10, 10), format::XRGB);
    test.fails(client, POOL, shm_pool::RESIZE, &[404], (POOL, 2));
}

#[test]
fn a_client_that_stops_reading_is_dropped() {
    let mut test = Test::new();
    let first = test.window((30, 30), 1);
    let second = test.window((30, 30), 2);
    test.host.stuck = Some(second);
    test.host.events.clear();
    test.server.key(&mut test.host, 0, 30, true);
    assert!(!test.server.is_connected(second));
    let events = test.host.events(first);
    let entered = (KEYBOARD, keyboard_event::ENTER);
    assert!(events.iter().any(|e| (e.0, e.1) == entered));
}

/// Random messages, most of them almost right, must never make it panic, read
/// outside a client's memory (`Fake` checks that) or hurt another client.
#[test]
fn survives_nonsense() {
    let mut seed = 1_u64;
    let mut random = move |end: u32| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 32) as u32 % end
    };
    let mut test = Test::new();
    let good = test.window((30, 30), 3);
    let mut bad = [test.window((20, 20), 1), test.window((20, 20), 2)];
    for _ in 0..50_000 {
        let i = random(2) as usize;
        if !test.server.is_connected(bad[i]) {
            bad[i] = test.window((20, 20), 1);
        }
        let client = bad[i];
        if random(8) == 0 {
            let pixels = vec![random(u32::MAX); random(500) as usize];
            test.host.queued.insert(client, pixels);
        }
        let mut words = vec![0; random(8) as usize];
        for word in &mut words {
            *word = match random(8) {
                0 => random(u32::MAX),
                1 => 0,
                2 => test.server.serial - random(3).min(test.server.serial),
                _ => random(24),
            };
        }
        let id = [random(24), SURFACE, XDG_SURFACE, POOL][random(4) as usize];
        let opcode = random(10) as u16;
        let _ = test.try_send(client, id, opcode, &words);
        match random(12) {
            0 => {
                let (x, y) = (random(200) as i32 - 100, random(100) as i32 - 50);
                test.server.motion(&mut test.host, 0, x, y);
            }
            1 => {
                let number = button::LEFT + random(3);
                let down = random(2) == 0;
                test.server.button(&mut test.host, 0, number, down);
            }
            2 => {
                let (key, down) = (random(256) as u8, random(2) == 0);
                test.server.key(&mut test.host, 0, key, down);
            }
            3 => test.server.frame(&mut test.host, 0),
            _ => {}
        }
        test.host.events.clear();
        assert!(test.server.is_connected(good));
    }
    for client in bad {
        test.server.disconnect(&mut test.host, client);
    }
    // Only the good client's memory is left, and it still works.
    assert_eq!(test.host.memory.len(), 1);
    test.server.button(&mut test.host, 0, button::LEFT, false);
    test.show(good, BUFFER);
    let (x, y) = test.position(good);
    test.move_to(0, 99);
    let (x, y) = (x.clamp(0, 170) + 15, y.clamp(0, 70) + 15);
    assert_eq!(test.color_at(x, y), 3);
}
