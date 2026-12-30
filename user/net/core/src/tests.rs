extern crate std;

use crate::{
    rules::{Rules, is_public},
    stack::{
        MAX_CLIENTS, MAX_GRANTS, MAX_ROOMS, MAX_STREAMS, MAX_STREAMS_EACH, STREAMS_IN_ROOM,
        Settings, Stack, Storage, StreamBuffers,
    },
};
use core::net::Ipv4Addr;
use internet::{EXAMPLE, GUEST, HELLO, Internet, LARGE, NAMES, OTHER, ROUTER, SILENT, Trouble};
use net_protocol::{Failure, flags, host_in, is_name, www_form};
use smoltcp::{
    phy::{self, Device, DeviceCapabilities},
    time::Instant,
};
use std::{boxed::Box, collections::VecDeque, format, vec, vec::Vec};

fn rules(text: &str) -> Rules {
    Rules::parse(text.as_bytes()).unwrap_or_else(|| panic!("{text:?} makes no sense"))
}

fn address(text: &str) -> Ipv4Addr {
    text.parse().unwrap()
}

#[test]
fn rules_that_make_no_sense() {
    let all = [
        "",
        " ",
        "*:80",
        "internet:80",
        "a b ",
        "a  b",
        "a..b",
        "a:0",
        "a:65536",
        "a:80:80",
        "a:",
        "10.0.0.1/33",
        "10.0.0.1/24",
        "10.0.0.0/x",
        "10.0.0",
        "300.1.2.3",
        "a/24",
        "ü.com",
        "a\0",
    ];
    for text in all {
        assert!(Rules::parse(text.as_bytes()).is_none(), "{text:?}");
    }
    assert!(Rules::parse(&[0xff]).is_none());
    assert!(Rules::parse(&[b'a'; 2000]).is_none());
    assert!(is_name("example.com.") && is_name("x_y-z") && !is_name("."));
    assert!(!is_name(&"a.".repeat(200)));
}

#[test]
fn hosts_in_arguments() {
    for (argument, host) in [
        ("example.com", Some("example.com")),
        ("http://example.com:8080/a?b=c", Some("example.com:8080")),
        ("example.com/index.html", Some("example.com")),
        ("https://me:secret@example.com#x", Some("example.com")),
        // Not a whole network.
        ("10.0.2.0/24", Some("10.0.2.0")),
        ("10.0.2.2:80", Some("10.0.2.2:80")),
        // These would be other rules.
        ("internet", None),
        ("Internet", Some("Internet")),
        ("internet:80", None),
        ("*", None),
        ("a b", None),
        ("-c", None),
        ("4", None),
        ("example.com:0", None),
        ("file:///etc", None),
        ("", None),
    ] {
        assert_eq!(host_in(argument), host, "{argument:?}");
        if let Some(host) = host {
            assert!(rules("*").cover(&rules(host)), "{host:?}");
        }
    }
    assert!(!rules("Internet").cover(&rules("example.com")));
}

#[test]
fn hosts_with_and_without_www() {
    let long = "a.".repeat(125) + "com";
    for (host, other) in [
        ("example.com", Some("www.example.com")),
        ("www.example.com", Some("example.com")),
        ("WWW.Example.com.", Some("Example.com.")),
        ("example.com:8080", Some("www.example.com:8080")),
        ("www.example.com:80", Some("example.com:80")),
        ("a.example.com", Some("www.a.example.com")),
        ("wwwexample.com", Some("www.wwwexample.com")),
        ("www.www.example.com", Some("www.example.com")),
        // None of these may turn into more than one site.
        ("www.com", None),
        ("www.com.", None),
        ("www.internet", None),
        ("internet:80", None),
        ("com", None),
        ("www.", None),
        ("www.10.0.2.2", None),
        ("10.0.2.2", None),
        ("10.0.2.2:80", None),
        (&long, None),
    ] {
        let found = www_form(host).map(|(before, rest)| format!("{before}{rest}"));
        assert_eq!(found.as_deref(), other, "{host:?}");
        if let Some(found) = found {
            assert_eq!(host_in(&found), Some(&*found));
        }
    }
}

#[test]
fn rules_cover_others() {
    let covers = |a, b| rules(a).cover(&rules(b));
    for (a, b) in [
        ("*", "internet 10.0.0.0/8 example.com *"),
        (
            "internet",
            "internet example.com:80 93.184.216.34 8.0.0.0/8:53",
        ),
        ("example.com", "EXAMPLE.com.:80 example.com"),
        ("10.0.0.0/8", "10.1.0.0/16 10.0.2.2:80"),
        ("a.com b.com:80", "b.com:80 a.com:1"),
        ("0.0.0.0/0", "10.0.2.2 0.0.0.0/0"),
    ] {
        assert!(covers(a, b), "{a:?} should cover {b:?}");
    }
    for (a, b) in [
        ("internet", "*"),
        ("internet", "10.0.2.2"),
        // These contain private networks.
        ("internet", "0.0.0.0/0"),
        ("internet", "8.0.0.0/5"),
        ("example.com", "www.example.com"),
        ("example.com", "com"),
        ("example.com:80", "example.com"),
        ("example.com:80", "example.com:443"),
        ("example.com", "93.184.216.34"),
        ("10.0.0.0/16", "10.0.0.0/8"),
        ("10.0.0.0/16", "10.1.0.0/24"),
        ("93.184.216.34", "example.com"),
        ("a.com", "a.com b.com"),
        ("0.0.0.0/0", "*"),
    ] {
        assert!(!covers(a, b), "{a:?} shouldn't cover {b:?}");
    }
}

#[test]
fn rules_for_addresses() {
    let public = address("93.184.216.34");
    let private = address("192.168.1.1");
    assert!(is_public(public) && !is_public(private));
    for text in [
        "127.0.0.1",
        "169.254.169.254",
        "172.31.0.1",
        "0.0.0.0",
        "255.255.255.255",
    ] {
        assert!(!is_public(address(text)), "{text}");
    }
    assert!(is_public(address("172.32.0.1")) && is_public(address("11.0.0.1")));
    assert!(rules("*").allow_address(private, None));
    assert!(rules("internet").allow_address(public, Some(1)));
    assert!(!rules("internet").allow_address(private, Some(1)));
    // Only the port, so no pings.
    let web = rules("93.184.216.34:80");
    assert!(web.allow_address(public, Some(80)));
    assert!(!web.allow_address(public, Some(81)) && !web.allow_address(public, None));
    // A name alone covers no address.
    assert!(!rules("example.com").allow_address(public, None));
}

/// The network card of these tests.
struct Cable {
    arrived: VecDeque<Vec<u8>>,
    sent: VecDeque<Vec<u8>>,
}

impl Device for Cable {
    type RxToken<'a> = Incoming;
    type TxToken<'a> = Outgoing<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Incoming, Outgoing<'_>)> {
        let packet = self.arrived.pop_front()?;
        Some((Incoming(packet), Outgoing(&mut self.sent)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Outgoing<'_>> {
        Some(Outgoing(&mut self.sent))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.max_transmission_unit = 1514;
        capabilities
    }
}

struct Incoming(Vec<u8>);

impl phy::RxToken for Incoming {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

struct Outgoing<'a>(&'a mut VecDeque<Vec<u8>>);

impl phy::TxToken for Outgoing<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
        let mut packet = vec![0; length];
        let result = f(&mut packet);
        self.0.push_back(packet);
        result
    }
}

/// Opens a stream like the service does, with memory if that's needed.
fn open(stack: &mut Stack, client: usize, to: Ipv4Addr, port: u16) -> Result<usize, Failure> {
    if let Some(room) = stack.needs_room() {
        let buffers = vec![StreamBuffers::NEW; STREAMS_IN_ROOM].leak();
        stack.add_room(room, buffers.try_into().expect("there are as many"));
    }
    stack.open(client, to, port)
}

fn receive(stack: &mut Stack, stream: u64, data: &mut [u8]) -> Result<usize, Failure> {
    stack.receive(0, stream, data.len(), |at, part| {
        data[at..][..part.len()].copy_from_slice(part)
    })
}

struct World {
    stack: Stack<'static>,
    cable: Cable,
    internet: Internet,
    now: u64,
}

const NOT_YET: Failure = Failure::NotYet;

impl World {
    fn new(trouble: Trouble) -> Self {
        Self::with_card(trouble, Some([2, 0, 0, 0, 0, 1]))
    }

    fn with_card(trouble: Trouble, card: Option<[u8; 6]>) -> Self {
        let mut cable = Cable {
            arrived: VecDeque::new(),
            sent: VecDeque::new(),
        };
        let storage = Box::leak(Box::new(Storage::NEW));
        let seed = 0x1234_5678_9abc_def0;
        let mut stack = Stack::new(storage, &mut cable, seed, 100, 0);
        stack.set_card(card, 0);
        Self {
            stack,
            cable,
            internet: Internet::new(trouble),
            now: 0,
        }
    }

    /// Lets some time pass. Returns whether there is news for the first client.
    fn step(&mut self) -> bool {
        self.stack.poll(&mut self.cable, self.now);
        for packet in self.cable.sent.drain(..) {
            self.internet.send(packet);
        }
        self.internet.poll(self.now);
        while let Some(packet) = self.internet.receive() {
            self.cable.arrived.push_back(packet);
        }
        self.now += 10;
        self.stack.take_news(0)
    }

    /// Repeats a call like a program does: only when there is news.
    fn wait<R>(
        &mut self,
        mut call: impl FnMut(&mut Stack<'static>) -> Result<R, Failure>,
    ) -> Result<R, Failure> {
        let end = self.now + 100_000;
        let mut news = true;
        while self.now < end {
            if news {
                match call(&mut self.stack) {
                    Err(Failure::NotYet) => {}
                    result => return result,
                }
            }
            news = self.step();
        }
        panic!("nobody told the program to try again");
    }

    fn connect(&mut self, client: usize, rules: &str) -> u64 {
        let grant = self.stack.grant(rules.as_bytes()).unwrap();
        self.stack.connect(client, grant).unwrap();
        grant
    }

    fn resolve(&mut self, name: &str) -> Result<Vec<Ipv4Addr>, Failure> {
        self.wait(|stack| stack.resolve(0, name.as_bytes()))
            .map(|found| found.iter().collect())
    }

    fn open(&mut self, to: Ipv4Addr, port: u16) -> Result<u64, Failure> {
        let stream = self.wait(|stack| open(stack, 0, to, port))? as u64;
        self.wait(|stack| match stack.state(0, stream)? {
            0 => Err(NOT_YET),
            _ => Ok(stream),
        })
    }

    fn get(&mut self, to: Ipv4Addr, path: &str) -> Result<Vec<u8>, Failure> {
        let stream = self.open(to, 80)?;
        let request = format!("GET {path} HTTP/1.1\r\nHost: test\r\n\r\n");
        let sent = self.wait(|stack| stack.send(0, stream, request.as_bytes()))?;
        assert_eq!(sent, request.len());
        let mut all = Vec::new();
        let mut part = vec![0; 10_000];
        loop {
            let count = self.wait(|stack| receive(stack, stream, &mut part))?;
            if count == 0 {
                break;
            }
            all.extend_from_slice(&part[..count]);
        }
        self.stack.close(0, stream)?;
        let head = all.windows(4).position(|four| four == b"\r\n\r\n").unwrap();
        Ok(all.split_off(head + 4))
    }
}

fn is_large(data: &[u8]) -> bool {
    data.len() == LARGE
        && data
            .iter()
            .zip(0..)
            .all(|(b, i)| usize::from(*b) == i % 251)
}

#[test]
fn gets_an_address() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    assert_eq!(world.resolve("example.com"), Ok(vec![EXAMPLE]));
    let expected = Settings {
        address: GUEST,
        prefix: 24,
        router: ROUTER,
        names: NAMES,
    };
    assert_eq!(world.stack.settings(), Some(expected));
}

#[test]
fn finds_names() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    assert_eq!(world.resolve("two.example.com"), Ok(vec![EXAMPLE, OTHER]));
    assert_eq!(world.resolve("Example.COM."), Ok(vec![EXAMPLE]));
    assert_eq!(world.resolve("nothing.example.com"), Err(Failure::NotFound));
    assert_eq!(world.resolve("private.example.com"), Ok(vec![ROUTER]));
    assert_eq!(world.resolve("10.0.2.2"), Err(Failure::BadArgument));
    assert_eq!(world.resolve("a b"), Err(Failure::BadArgument));
}

#[test]
fn names_lead_to_no_private_address() {
    let mut world = World::new(Trouble::default());
    for rules in ["internet", "private.example.com"] {
        world.connect(0, rules);
        let found = world.resolve("private.example.com");
        assert_eq!(found, Err(Failure::Private));
        assert_eq!(world.open(ROUTER, 80), Err(Failure::NotAllowed));
    }
    // Unless another rule allows it.
    world.connect(0, "private.example.com 10.0.2.2:80");
    assert_eq!(world.resolve("private.example.com"), Ok(vec![ROUTER]));
    assert!(world.get(ROUTER, "/").is_ok());
}

#[test]
fn only_reaches_what_it_may() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "example.com:80");
    // Not before it asked for the name.
    assert_eq!(world.open(EXAMPLE, 80), Err(Failure::NotAllowed));
    let questions = world.internet.questions;
    assert_eq!(world.resolve("two.example.com"), Err(Failure::NotAllowed));
    assert_eq!(world.internet.questions, questions);
    assert_eq!(world.resolve("example.com"), Ok(vec![EXAMPLE]));
    assert_eq!(world.get(EXAMPLE, "/"), Ok(HELLO.into()));
    assert_eq!(world.open(EXAMPLE, 81), Err(Failure::NotAllowed));
    assert_eq!(world.open(OTHER, 80), Err(Failure::NotAllowed));
    let ping = world.stack.ping(0, EXAMPLE, 1, b"");
    assert_eq!(ping, Err(Failure::NotAllowed));
    // What one program knows is no use to another.
    let grant = world.stack.grant(b"two.example.com").unwrap();
    world.stack.connect(1, grant).unwrap();
    let open = open(&mut world.stack, 1, EXAMPLE, 80);
    assert_eq!(open, Err(Failure::NotAllowed));
}

#[test]
fn loads_pages() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "internet");
    // More than there are streams.
    for _ in 0..40 {
        assert_eq!(world.get(EXAMPLE, "/"), Ok(HELLO.into()));
    }
    assert!(is_large(&world.get(OTHER, "/large").unwrap()));
}

#[test]
fn survives_a_bad_network() {
    for lose_one_of in [7, 10, 23] {
        let mut world = World::new(Trouble {
            lose_one_of,
            nonsense: true,
            ..Trouble::default()
        });
        world.connect(0, "internet");
        assert_eq!(world.resolve("example.com"), Ok(vec![EXAMPLE]));
        assert!(is_large(&world.get(EXAMPLE, "/large").unwrap()));
    }
}

#[test]
fn says_what_is_wrong() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    assert_eq!(world.open(EXAMPLE, 81), Err(Failure::Refused));
    assert_eq!(world.open(SILENT, 80), Err(Failure::TimedOut));
    assert_eq!(world.get(EXAMPLE, "/rude"), Err(Failure::Broken));
    assert_eq!(world.open(EXAMPLE, 0), Err(Failure::BadArgument));
    let send = world.stack.send(0, 15, b"hi");
    assert_eq!(send, Err(Failure::BadArgument));
}

#[test]
fn waits_when_the_other_side_does() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    let stream = world.open(EXAMPLE, 80).unwrap();
    assert_eq!(
        world.stack.state(0, stream),
        Ok(flags::OPEN | flags::CAN_SEND)
    );
    assert_eq!(receive(&mut world.stack, stream, &mut [0; 9]), Err(NOT_YET));
    // The rest stays with the program.
    let sent = world.stack.send(0, stream, &[b'x'; 40_000]).unwrap();
    assert!(sent < 40_000);
    assert_eq!(world.stack.send(0, stream, b"x"), Err(NOT_YET));
    assert_eq!(world.stack.state(0, stream), Ok(flags::OPEN));
    assert_eq!(world.wait(|stack| stack.send(0, stream, b"x")), Ok(1));
}

#[test]
fn is_fast_from_far_away() {
    let mut world = World::new(Trouble {
        delay: 200,
        ..Trouble::default()
    });
    world.connect(0, "*");
    // The connection, the question and three times what there is room for.
    let start = world.now;
    let page = world.get(EXAMPLE, "/large").unwrap();
    assert!(is_large(&page));
    let time = world.now - start;
    assert!(time < 1500, "took {time} ms");
}

#[test]
fn is_fast_after_a_break() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    world.resolve("example.com").unwrap();
    for quiet in [0, 20_000, 40_000, 70_000, 200_000] {
        let end = world.now + quiet;
        while world.now < end {
            world.step();
        }
        let start = world.now;
        let found = world.resolve("example.com").unwrap();
        let stream = world.open(found[0], 80).unwrap();
        world.stack.close(0, stream).unwrap();
        let time = world.now - start;
        assert!(time < 200, "took {time} ms after {quiet} ms");
    }
}

#[test]
fn is_enough_for_a_browser() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    for _ in 0..30 {
        world.open(EXAMPLE, 80).unwrap();
    }
}

#[test]
fn delivers_the_rest_after_closing() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    let stream = world.open(EXAMPLE, 80).unwrap();
    world.stack.send(0, stream, b"GET /").unwrap();
    world.stack.finish(0, stream).unwrap();
    let after = world.stack.send(0, stream, b" ");
    assert_eq!(after, Err(Failure::Broken));
    world.stack.close(0, stream).unwrap();
    let state = world.stack.state(0, stream);
    assert_eq!(state, Err(Failure::BadArgument));
}

#[test]
fn pings() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    world
        .wait(|stack| stack.ping(0, EXAMPLE, 7, b"abc"))
        .unwrap();
    let pong = world.wait(|stack| stack.pong(0)).unwrap();
    assert_eq!((pong.from, pong.number, pong.length), (EXAMPLE, 7, 3));
    assert!(pong.time <= 50);
    // The service may have had nothing to do for a while.
    world.now += 400;
    world.stack.set_time(world.now);
    world.stack.ping(0, EXAMPLE, 8, b"").unwrap();
    let pong = world.wait(|stack| stack.pong(0)).unwrap();
    assert!(pong.number == 8 && pong.time <= 50);
    // Each program only gets its own answers.
    let grant = world.stack.grant(b"*").unwrap();
    world.stack.connect(1, grant).unwrap();
    world.stack.ping(1, ROUTER, 7, b"").unwrap();
    for _ in 0..10 {
        world.step();
    }
    assert_eq!(world.stack.pong(0), Err(NOT_YET));
    assert_eq!(world.stack.pong(1).map(|pong| pong.from), Ok(ROUTER));
}

#[test]
fn notices_that_there_is_no_network() {
    let mut world = World::with_card(Trouble::default(), None);
    world.connect(0, "*");
    assert_eq!(world.resolve("example.com"), Err(Failure::Offline));
    // A card, but nobody at the other end.
    let mut world = World::new(Trouble {
        lose_one_of: 1,
        nonsense: false,
        ..Trouble::default()
    });
    world.connect(0, "*");
    assert_eq!(world.open(EXAMPLE, 80), Err(Failure::Offline));
    assert!(world.now >= 10_000 && world.now < 11_000);
    // One that shows up later.
    world.internet = Internet::new(Trouble::default());
    world.stack.set_card(Some([2, 0, 0, 0, 0, 2]), world.now);
    assert_eq!(world.resolve("example.com"), Ok(vec![EXAMPLE]));
    // And one that somebody takes out.
    world.stack.set_card(None, world.now);
    assert_eq!(world.open(EXAMPLE, 80), Err(Failure::Offline));
}

#[test]
fn goes_on_after_the_driver_restarts() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    let stream = world.open(EXAMPLE, 80).unwrap();
    let settings = world.stack.settings();
    // All packets on their way are lost, and it takes a moment.
    for _ in 0..50 {
        world.step();
        world.cable.arrived.clear();
    }
    world.stack.set_card(Some([2, 0, 0, 0, 0, 1]), world.now);
    assert_eq!(world.stack.settings(), settings);
    let request = b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n";
    let sent = world.wait(|stack| stack.send(0, stream, request));
    assert_eq!(sent, Ok(request.len()));
    let mut data = [0; 1000];
    let count = world.wait(|stack| receive(stack, stream, &mut data));
    assert!(count.is_ok_and(|count| count > 0));
}

#[test]
fn grants_end_with_what_they_came_from() {
    let mut world = World::new(Trouble::default());
    let root = world.connect(0, "internet");
    let stack = &mut world.stack;
    // Init gets the same one again, after a restart.
    assert_eq!(stack.grant(b"internet"), Ok(root));
    let child = stack.share(root, b"example.com two.example.com").unwrap();
    let grandchild = stack.share(child, b"example.com:80").unwrap();
    assert_eq!(stack.share(child, b"internet"), Err(Failure::NotAllowed));
    assert_eq!(stack.share(root, b"?"), Err(Failure::BadArgument));
    stack.connect(1, child).unwrap();
    stack.connect(2, grandchild).unwrap();
    stack.remove_grant(child);
    assert!(stack.is_connected(0) && !stack.is_connected(1) && !stack.is_connected(2));
    assert_eq!(stack.connect(2, grandchild), Err(Failure::Unreachable));
    assert_eq!(
        stack.share(child, b"example.com"),
        Err(Failure::Unreachable)
    );
    let send = open(stack, 1, EXAMPLE, 80);
    assert_eq!(send, Err(Failure::NotAllowed));
    // They don't run out.
    for _ in 0..3 * MAX_GRANTS {
        let id = stack.share(root, b"example.com").unwrap();
        stack.remove_grant(id);
    }
    let made = (0..MAX_GRANTS).map(|_| stack.share(root, b"example.com"));
    assert_eq!(made.last(), Some(Err(Failure::TooManyOpen)));
}

#[test]
fn one_program_cannot_take_all_streams() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    assert_eq!(world.resolve("example.com"), Ok(vec![EXAMPLE]));
    let opened = (0..MAX_STREAMS).map_while(|_| open(&mut world.stack, 0, EXAMPLE, 80).ok());
    assert_eq!(opened.count(), MAX_STREAMS_EACH);
    // They are free again at the end.
    world.stack.disconnect(0);
    for client in 0..MAX_CLIENTS {
        world.connect(client, "*");
    }
    assert!(open(&mut world.stack, 0, EXAMPLE, 80).is_ok());
    assert!(open(&mut world.stack, 1, EXAMPLE, 80).is_ok());
}

/// As threads of a browser do.
#[test]
fn looks_up_many_names_at_once() {
    let mut world = World::new(Trouble {
        delay: 200,
        ..Trouble::default()
    });
    world.connect(0, "internet");
    let names = [
        "example.com",
        "two.example.com",
        "www.example.com",
        "private.example.com",
        "nothing.example.com",
    ];
    let mut found = names.map(|_| Err(NOT_YET));
    while world.now < 5_000 && found.contains(&Err(NOT_YET)) {
        for (name, found) in names.iter().zip(&mut found) {
            if *found == Err(NOT_YET) {
                *found = world
                    .stack
                    .resolve(0, name.as_bytes())
                    .map(|all| all.iter().count());
            }
        }
        world.step();
    }
    let expected = [
        Ok(1),
        Ok(2),
        Ok(1),
        Err(Failure::Private),
        Err(Failure::NotFound),
    ];
    assert_eq!(found, expected);
    // Nobody asked twice.
    assert_eq!(world.internet.questions, names.len());
}

#[test]
fn memory_for_streams_comes_and_goes() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    let streams: Vec<_> = (0..MAX_STREAMS_EACH)
        .map(|_| world.wait(|stack| open(stack, 0, EXAMPLE, 81)).unwrap())
        .collect();
    assert_eq!(world.stack.take_room(), None);
    for stream in streams {
        world.stack.close(0, stream as u64).unwrap();
    }
    let end = world.now + 40_000;
    while world.now < end {
        world.step();
    }
    let mut rooms = 0;
    while world.stack.take_room().is_some() {
        rooms += 1;
    }
    assert_eq!(rooms, MAX_STREAMS_EACH.div_ceil(STREAMS_IN_ROOM) - 1);
    // One is left, and more can come again.
    assert_eq!(world.stack.needs_room(), None);
    assert!(world.get(EXAMPLE, "/").is_ok());
    const { assert!(MAX_ROOMS * STREAMS_IN_ROOM == MAX_STREAMS) };
}

/// What programs see without asking is what they would hear.
#[test]
fn shows_how_streams_are() {
    let mut world = World::new(Trouble::default());
    world.connect(0, "*");
    let mut shown = [0; MAX_STREAMS];
    let good = world.wait(|stack| open(stack, 0, EXAMPLE, 80)).unwrap();
    let bad = open(&mut world.stack, 0, EXAMPLE, 81).unwrap();
    let mut seen = Vec::new();
    for i in 0..200 {
        if i == 50 {
            world
                .stack
                .send(0, good as u64, b"GET / HTTP/1.1\r\nHost: a\r\n\r\n")
                .unwrap();
        }
        world.stack.take_states(|client, stream, state| {
            assert_eq!(client, 0);
            shown[stream] = state;
        });
        for stream in [good, bad] {
            let state = u64::from(shown[stream]);
            if state & flags::KNOWN != 0 {
                let said = world.stack.state(0, stream as u64);
                assert_eq!(said, Ok(state & !flags::KNOWN));
            }
        }
        seen.push(shown[good]);
        world.step();
    }
    assert_eq!(shown[bad], 0);
    assert_eq!(world.stack.state(0, bad as u64), Err(Failure::Refused));
    seen.dedup();
    let known = |flags: u64| (flags::KNOWN | flags) as u8;
    let open = flags::OPEN | flags::CAN_SEND;
    assert_eq!(
        seen,
        [known(0), known(open), known(open | flags::CAN_RECEIVE)]
    );
}
