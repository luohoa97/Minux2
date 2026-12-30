//! Clients of the network service.

use crate::{LOG, MEMORY, SPACE};
use abi::{Error, kind};
use core::{net::Ipv4Addr, num::NonZeroU32};
use rt::{
    Endpoint, Notification, clock,
    loader::{WINDOW, add_tables},
    names::look_up,
    network::{self, Failure, Network, Stream, flags},
    object::{delete, make, make_region, reset, unmap},
    service::EXTRAS,
};

/// What init's service list grants.
const GRANT: Endpoint = Endpoint(EXTRAS + 3);

/// Where buffers go. Nothing else here uses addresses like these.
const FIRST: u64 = 0x10_0000_0000;
const SECOND: u64 = FIRST + network::ALL_FRAMES * abi::FRAME_SIZE;

/// The fake internet of the tests, which `xtask/internet` describes.
const ROUTER: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
const EXAMPLE: Ipv4Addr = Ipv4Addr::new(93, 184, 216, 34);
const HELLO: &[u8] = b"Hello from a tiny internet!\n";
const LARGE: usize = 300_000;

/// How long anything can take, in milliseconds.
const LIMIT: u64 = 20_000;

/// Says which check failed.
fn expect(what: &str, fine: bool) -> Option<()> {
    if !fine {
        let _ = LOG.line(format_args!("demo: FAILED: {what}"));
    }
    fine.then_some(())
}

struct Client {
    network: Network,
    news: Notification,
}

impl Client {
    fn connect(grant: Endpoint, memory: u64, address: u64) -> Result<Self, Failure> {
        let news = Notification(make(memory, kind::NOTIFICATION)?);
        // SAFETY: the callers pick addresses that nothing uses, or not any more.
        let network = unsafe { Network::connect(grant, (news, 1), SPACE, memory, address) }?;
        Ok(Self { network, news })
    }

    fn wait<R>(
        &mut self,
        call: impl FnMut(&mut Network) -> Result<R, Failure>,
    ) -> Result<R, Failure> {
        self.network.wait(self.news, LIMIT, call)
    }

    fn resolve(&mut self, name: &str) -> Result<Ipv4Addr, Failure> {
        self.wait(|network| network.resolve(name))
            .map(|found| found.as_slice()[0])
    }

    fn open(&mut self, to: Ipv4Addr, port: u16) -> Result<Stream, Failure> {
        let stream = self.wait(|network| network.open(to, port))?;
        self.wait(|network| match network.state(stream)? {
            0 => Err(Failure::NotYet),
            _ => Ok(stream),
        })
    }

    /// Loads a page, and gives what comes after the header to `f`.
    fn get(&mut self, path: &str, mut f: impl FnMut(&[u8])) -> Result<(), Failure> {
        let stream = self.open(EXAMPLE, 80)?;
        for part in ["GET ", path, " HTTP/1.1\r\nHost: example.com\r\n\r\n"] {
            let sent = self.wait(|network| network.send(stream, part.as_bytes()))?;
            if sent != part.len() {
                return Err(Failure::Broken);
            }
        }
        let mut data = [0; 1000];
        // How much of the end of the header was there.
        let mut matched = 0;
        loop {
            let count = self.wait(|network| network.receive(stream, &mut data))?;
            if count == 0 {
                return self.network.close(stream);
            }
            let mut rest = &data[..count];
            while matched < 4
                && let Some((first, others)) = rest.split_first()
            {
                rest = others;
                matched = match *first == b"\r\n\r\n"[matched] {
                    true => matched + 1,
                    false => (*first == b'\r').into(),
                };
            }
            f(rest);
        }
    }

    /// Loads the first page, and checks it.
    fn get_hello(&mut self) -> Result<bool, Failure> {
        let (mut fine, mut length) = (true, 0);
        self.get("/", |part| {
            fine &= HELLO[length..].starts_with(part);
            length += part.len();
        })?;
        Ok(fine && length == HELLO.len())
    }
}

pub fn use_everything() -> Option<()> {
    let mut client = Client::connect(GRANT, MEMORY, FIRST).ok()?;
    let found = client.resolve("example.com");
    expect("the address", found == Ok(EXAMPLE))?;
    let found = client.resolve("nothing.example.com");
    expect("no address", found == Err(Failure::NotFound))?;
    expect("a page", client.get_hello() == Ok(true))?;
    LOG.line(format_args!("demo: loaded a page")).ok()?;

    let start = clock();
    let (mut fine, mut length) = (true, 0);
    let result = client.get("/large", |part| {
        for byte in part {
            fine &= usize::from(*byte) == length % 251;
            length += 1;
        }
    });
    expect("a large page", result == Ok(()) && fine && length == LARGE)?;
    let time = clock() - start;
    LOG.line(format_args!("demo: loaded {length} bytes in {time} ms"))
        .ok()?;

    client
        .wait(|network| network.ping(EXAMPLE, 7, b"hello"))
        .ok()?;
    let pong = client.wait(Network::pong).ok()?;
    let fine = (pong.from, pong.number, pong.length) == (EXAMPLE, 7, 5);
    expect("a pong", fine)?;
    LOG.line(format_args!("demo: got a pong")).ok()?;

    let found = client.resolve("private.example.com");
    expect("no private name", found == Err(Failure::Private))?;
    let result = client.open(ROUTER, 80);
    expect("no private address", result == Err(Failure::NotAllowed))?;
    let result = client.open(EXAMPLE, 81);
    expect("a closed port", result == Err(Failure::Refused))?;

    share(&mut client)?;
    LOG.line(format_args!("demo: shared one host")).ok()?;
    come_and_go()?;
    LOG.line(format_args!("demo: came and went")).ok()
}

/// Gives someone less, and takes it back.
fn share(client: &mut Client) -> Option<()> {
    add_tables(MEMORY, SPACE, WINDOW).ok()?;
    let region = make_region(MEMORY, 4).ok()?;
    let result = network::share(GRANT, "*", SPACE, region);
    expect("no more than there is", result == Err(Failure::NotAllowed))?;
    let grant = network::share(GRANT, "example.com:80", SPACE, region).ok()?;
    let mut other = Client::connect(Endpoint(grant), MEMORY, SECOND).ok()?;
    let found = other.resolve("two.example.com");
    expect("no other name", found == Err(Failure::NotAllowed))?;
    expect("the name", other.resolve("example.com") == Ok(EXAMPLE))?;
    expect("a shared page", other.get_hello() == Ok(true))?;
    let stream = other.open(EXAMPLE, 80).ok()?;
    reset(region).ok()?;
    // The service finds out soon.
    let end = clock() + LIMIT;
    while other.network.state(stream) == Ok(flags::OPEN | flags::CAN_SEND) {
        if clock() > end {
            return expect("an end", false);
        }
        rt::sleep(50);
    }
    let result = other.network.state(stream);
    expect("the end", result == Err(Failure::Unreachable))?;
    let result = Client::connect(Endpoint(grant), MEMORY, SECOND);
    expect("no way back", result.is_err())?;
    for page in 0..network::ALL_FRAMES {
        // SAFETY: nothing uses it any more.
        unsafe { unmap(SPACE, SECOND + page * abi::FRAME_SIZE) }.ok()?;
    }
    expect("the first one still works", client.get_hello() == Ok(true))
}

/// Connects more often than there is room for. Each one ends without a word.
fn come_and_go() -> Option<()> {
    let region = make_region(MEMORY, 8).ok()?;
    for _ in 0..40 {
        let news = Notification(make(region, kind::NOTIFICATION).ok()?);
        // SAFETY: the last one's buffer isn't mapped any more.
        let network = unsafe { Network::connect(GRANT, (news, 1), SPACE, MEMORY, SECOND) };
        let mut network = network.ok()?;
        // One stream that nobody closes.
        network.open(EXAMPLE, 80).ok()?;
        for page in 0..network::ALL_FRAMES {
            // SAFETY: nothing uses it any more.
            unsafe { unmap(SPACE, SECOND + page * abi::FRAME_SIZE) }.ok()?;
        }
        reset(region).ok()?;
        // Handles stay in the table otherwise.
        let _ = delete(news.0);
    }
    Some(())
}

/// May only load pages from one host.
pub fn use_one_host() -> Option<()> {
    let mut client = Client::connect(GRANT, MEMORY, FIRST).ok()?;
    let result = client.open(EXAMPLE, 80);
    expect("no address yet", result == Err(Failure::NotAllowed))?;
    let found = client.resolve("two.example.com");
    expect("no other name", found == Err(Failure::NotAllowed))?;
    expect("the name", client.resolve("example.com") == Ok(EXAMPLE))?;
    expect("a page", client.get_hello() == Ok(true))?;
    let result = client.network.ping(EXAMPLE, 1, b"");
    expect("no ping", result == Err(Failure::NotAllowed))?;
    // The service itself, without a grant, is good for nothing.
    let service = look_up("network").ok()?;
    let result = Client::connect(service, MEMORY, SECOND).map(|_| ());
    expect("no grant", result == Err(Failure::NotAllowed))?;
    // Only init's own capability can ask for more.
    let result = network::grant(service, "*", NonZeroU32::MAX);
    expect("no grants", result == Ok::<_, Error>(None))?;
    LOG.line(format_args!("demo: only reached one host")).ok()
}

/// Crashes the driver in the middle of a download, which goes on once there is a new one.
pub fn crash_driver() -> Option<()> {
    let mut client = Client::connect(GRANT, MEMORY, FIRST).ok()?;
    let mut other = Client::connect(GRANT, MEMORY, SECOND).ok()?;
    let crash = rt::netcard::CRASH;
    let (mut fine, mut length) = (true, 0);
    let result = client.get("/large", |part| {
        if length == 0 {
            let _ = LOG.line(format_args!("demo: crashing the driver"));
            fine &= other
                .wait(|network| network.ping(EXAMPLE, 1, crash))
                .is_ok();
        }
        for byte in part {
            fine &= usize::from(*byte) == length % 251;
            length += 1;
        }
    });
    expect("the rest", result == Ok(()) && fine && length == LARGE)?;
    LOG.line(format_args!("demo: got the rest of the download"))
        .ok()?;
    expect("another page", other.get_hello() == Ok(true))?;
    LOG.line(format_args!("demo: back online")).ok()
}

/// Pings the router of QEMU's own network, which isn't the fake one.
pub fn ping_router() -> Option<()> {
    let mut client = Client::connect(GRANT, MEMORY, FIRST).ok()?;
    match client.wait(|network| network.ping(ROUTER, 1, b"hi")) {
        Err(Failure::Offline) => {
            return LOG.line(format_args!("demo: there is no network")).ok();
        }
        result => result.ok()?,
    }
    let pong = client.wait(Network::pong).ok()?;
    expect("the router", pong.from == ROUTER && pong.length == 2)?;
    let own = client.network.settings().ok()?.address;
    LOG.line(format_args!("demo: {ROUTER} answered {own}")).ok()
}
