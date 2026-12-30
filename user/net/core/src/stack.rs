//! The connections of programs, and the protocols below them.

use crate::rules::{Rules, allows_port, is_public, is_same_name};
use core::net::Ipv4Addr;
use net_protocol::{Failure, MAX_ADDRESSES, MAX_NAME, MAX_PING, flags, is_name};
use smoltcp::{
    iface::{
        Config, Interface, PollIngressSingleResult, PollResult, SocketHandle, SocketSet,
        SocketStorage,
    },
    phy::{ChecksumCapabilities, Device, TxToken},
    socket::{
        dhcpv4,
        dns::{self, DnsQuery, GetQueryResultError, QueryHandle},
        icmp, tcp,
    },
    time::{Duration, Instant},
    wire::{
        ArpOperation, ArpPacket, ArpRepr, DnsQueryType, EthernetAddress, EthernetFrame,
        EthernetProtocol, HardwareAddress, Icmpv4Packet, Icmpv4Repr, IpAddress, IpCidr, Ipv4Cidr,
    },
};

/// How many programs can be connected at the same time.
pub const MAX_CLIENTS: usize = 16;
/// How many grants there can be.
pub const MAX_GRANTS: usize = 32;
/// How many streams share a [`Room`], and how many of those there can be.
pub const STREAMS_IN_ROOM: usize = 3;
pub const MAX_ROOMS: usize = 84;
/// How many streams there can be, and how many of one program. A browser opens up to six to
/// each host, keeps many for later, and gives up on pictures when it can't have more.
pub const MAX_STREAMS: usize = STREAMS_IN_ROOM * MAX_ROOMS;
pub const MAX_STREAMS_EACH: usize = 200;
const _: () = assert!(MAX_STREAMS <= net_protocol::MAX_STATES);
/// How many names a program can ask about at once.
const MAX_QUESTIONS: usize = 8;
/// How many pings can wait for an answer.
const MAX_PINGS: usize = 16;
/// How many addresses a program can use because of their names.
const MAX_KNOWN: usize = 16;

/// Bytes that wait for the program, and for the network. The other side sends only as many
/// as there is room for, and then waits for an answer. That can take a third of a second
/// from the other end of the world.
const RECEIVE_ROOM: usize = 128 << 10;
const SEND_ROOM: usize = 32 << 10;
const PING_PACKETS: usize = 4;
/// Every packet has 8 bytes before the data.
const PING_ROOM: usize = PING_PACKETS * (MAX_PING + 8);

/// How long to use a neighbour's hardware address before asking again. smoltcp forgets it
/// after a minute.
const NEIGHBORS_FOR: u64 = 45_000;

/// How long to wait for the card and an address before there is no network, in
/// milliseconds.
const OFFLINE_AFTER: u64 = 10_000;
/// How long the other side can take to answer.
const STREAM_TIMEOUT: u64 = 30_000;
/// How long a closed stream can take to deliver the rest.
const LINGER: u64 = 30_000;
/// After this, nobody waits for the answer to a ping any more.
const PING_TIMEOUT: u64 = 30_000;
/// The resolver gives up after 10 seconds for each server. A name that doesn't exist
/// fails sooner.
const NAME_TIMEOUT: u64 = 10_000;

/// After an answer, how long a program can take to ask for it. Later it could be wrong.
const ANSWER_FOR: u64 = 60_000;

/// How many packets to handle before looking at calls again.
const PACKETS_AT_ONCE: usize = 64;

/// The first port on this side. smoltcp needs a new one for each stream.
const FIRST_PORT: u16 = 49152;

/// The memory for everything, which is too large for a stack.
pub struct Storage<'a> {
    sockets: [SocketStorage<'a>; MAX_STREAMS + 3],
    queries: [Option<DnsQuery>; MAX_CLIENTS * MAX_QUESTIONS],
    ping: [([icmp::PacketMetadata; PING_PACKETS], [u8; PING_ROOM]); 2],
    streams: [Option<Stream>; MAX_STREAMS],
    clients: [Client; MAX_CLIENTS],
    grants: [Grant; MAX_GRANTS],
}

impl Storage<'_> {
    pub const NEW: Self = Self {
        sockets: [SocketStorage::EMPTY; MAX_STREAMS + 3],
        queries: [const { None }; MAX_CLIENTS * MAX_QUESTIONS],
        ping: [([icmp::PacketMetadata::EMPTY; PING_PACKETS], [0; PING_ROOM]); 2],
        streams: [const { None }; MAX_STREAMS],
        clients: [const { Client::NEW }; MAX_CLIENTS],
        grants: [Grant::FREE; MAX_GRANTS],
    };
}

/// Memory for the data of some streams. It's only there while there are that many. See
/// [`Stack::needs_room`].
pub type Room = [StreamBuffers; STREAMS_IN_ROOM];

#[derive(Clone, Copy)]
pub struct StreamBuffers {
    receive: [u8; RECEIVE_ROOM],
    send: [u8; SEND_ROOM],
}

impl StreamBuffers {
    pub const NEW: Self = Self {
        receive: [0; RECEIVE_ROOM],
        send: [0; SEND_ROOM],
    };
}

#[derive(Clone, Copy)]
struct Grant {
    /// 0 if there is none.
    id: u64,
    /// The one that it was made from, or 0.
    parent: u64,
    rules: Rules,
}

impl Grant {
    const FREE: Self = Self {
        id: 0,
        parent: 0,
        rules: Rules::NONE,
    };
}

/// What a program asked about a name.
struct Question {
    name: [u8; MAX_NAME],
    length: usize,
    since: u64,
    state: Answer,
}

enum Answer {
    /// There is no network yet.
    Unasked,
    Asked(QueryHandle),
    Here(Result<Addresses, Failure>),
}

impl Question {
    fn name(&self) -> &str {
        str::from_utf8(&self.name[..self.length]).unwrap_or("")
    }
}

/// The addresses of a name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Addresses {
    pub all: [Option<Ipv4Addr>; MAX_ADDRESSES],
}

impl Addresses {
    fn add(&mut self, address: Ipv4Addr) {
        if let Some(place) = self.all.iter_mut().find(|place| place.is_none()) {
            *place = Some(address);
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = Ipv4Addr> {
        self.all.iter().flatten().copied()
    }
}

struct Client {
    /// 0 if nobody is connected.
    grant: u64,
    questions: [Option<Question>; MAX_QUESTIONS],
    /// Addresses that a rule for a name led to, with the port of the rule.
    known: [Option<(Ipv4Addr, Option<u16>)>; MAX_KNOWN],
    next_known: usize,
    pong: Option<Pong>,
    /// Something happened that it doesn't know about.
    news: bool,
}

impl Client {
    const NEW: Self = Self {
        grant: 0,
        questions: [const { None }; MAX_QUESTIONS],
        known: [None; MAX_KNOWN],
        next_known: 0,
        pong: None,
        news: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pong {
    pub from: Ipv4Addr,
    pub number: u16,
    /// In milliseconds.
    pub time: u64,
    pub length: usize,
}

/// A ping without an answer.
#[derive(Clone, Copy)]
struct Ping {
    client: usize,
    to: Ipv4Addr,
    /// What the program calls it.
    number: u16,
    /// What it's called on the network.
    sequence: u16,
    since: u64,
}

struct Stream {
    socket: SocketHandle,
    /// Nobody, if it's free or only delivers the rest.
    owner: Option<usize>,
    /// When it was opened, or later closed.
    since: u64,
    /// Whether the other side ever answered.
    answered: bool,
    /// How it was when its owner last heard of it.
    seen: Seen,
    /// What [`Stack::take_states`] last said.
    shown: u8,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Seen {
    state: tcp::State,
    received: usize,
    can_send: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub router: Ipv4Addr,
    pub names: Ipv4Addr,
}

/// What the driver said about the card.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Card {
    /// Nothing yet.
    Unknown,
    Missing,
    Here,
}

pub struct Stack<'a> {
    interface: Interface,
    sockets: SocketSet<'a>,
    dhcp: SocketHandle,
    dns: SocketHandle,
    icmp: SocketHandle,
    /// Those of a room are next to each other. Without memory, there are none.
    streams: &'a mut [Option<Stream>; MAX_STREAMS],
    clients: &'a mut [Client; MAX_CLIENTS],
    grants: &'a mut [Grant; MAX_GRANTS],
    pings: [Option<Ping>; MAX_PINGS],
    settings: Option<Settings>,
    card: Card,
    /// The identifier and the next sequence number of pings.
    ping_id: u16,
    next_ping: u16,
    next_port: u16,
    next_grant: u64,
    now: u64,
    started: u64,
    /// Whether programs may still wait for the first address.
    starting: bool,
    /// Whether a program is about to need the router or the server for names.
    needs_neighbors: bool,
    /// When this last asked for their hardware addresses.
    asked_neighbors: Option<u64>,
}

impl<'a> Stack<'a> {
    /// The card follows with [`Self::set_card`]. `seed` should be hard to guess, or
    /// others could answer in place of a server. Grants get numbers from `first_grant`
    /// on.
    pub fn new(
        storage: &'a mut Storage<'a>,
        device: &mut impl Device,
        seed: u64,
        first_grant: u64,
        now: u64,
    ) -> Self {
        let mut config = Config::new(EthernetAddress::default().into());
        config.random_seed = seed;
        let interface = Interface::new(config, device, instant(now));
        let mut sockets = SocketSet::new(&mut storage.sockets[..]);
        let dhcp = sockets.add(dhcpv4::Socket::new());
        let dns = sockets.add(dns::Socket::new(&[], &mut storage.queries[..]));
        let [receive, send] = storage
            .ping
            .each_mut()
            .map(|(meta, data)| icmp::PacketBuffer::new(&mut meta[..], &mut data[..]));
        let mut icmp = icmp::Socket::new(receive, send);
        // Not the bits that the numbers of streams start with.
        let ping_id = (seed >> 32) as u16 | 1;
        icmp.bind(icmp::Endpoint::Ident(ping_id))
            .expect("it's a new socket");
        let icmp = sockets.add(icmp);
        Self {
            interface,
            sockets,
            dhcp,
            dns,
            icmp,
            streams: &mut storage.streams,
            clients: &mut storage.clients,
            grants: &mut storage.grants,
            pings: [None; MAX_PINGS],
            settings: None,
            card: Card::Unknown,
            ping_id,
            next_ping: 0,
            next_port: FIRST_PORT + (seed >> 48) as u16 % (u16::MAX - FIRST_PORT),
            next_grant: first_grant.max(1),
            now,
            started: now,
            starting: true,
            needs_neighbors: false,
            asked_neighbors: None,
        }
    }

    /// Says which address the card has, or that there is none. If it's the same as before,
    /// everything goes on.
    pub fn set_card(&mut self, address: Option<[u8; 6]>, now: u64) {
        self.now = now;
        let Some(address) = address.map(EthernetAddress) else {
            self.card = Card::Missing;
            self.use_settings(None);
            return;
        };
        let before = core::mem::replace(&mut self.card, Card::Here);
        if before == Card::Here && self.interface.hardware_addr() == address.into() {
            return;
        }
        self.interface.set_hardware_addr(address.into());
        self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).reset();
        self.use_settings(None);
        self.starting = true;
    }

    /// Call this before the calls of programs, which can come long after the last
    /// [`Self::poll`].
    pub fn set_time(&mut self, now: u64) {
        self.now = now;
    }

    // Grants.

    /// Makes a grant for init. The same rules share one, so that restarts don't use
    /// them up.
    pub fn grant(&mut self, rules: &[u8]) -> Result<u64, Failure> {
        let rules = Rules::parse(rules).ok_or(Failure::BadArgument)?;
        let same = |g: &&Grant| g.id != 0 && g.parent == 0 && g.rules.as_str() == rules.as_str();
        match self.grants.iter().find(same) {
            Some(grant) => Ok(grant.id),
            None => self.add_grant(0, rules),
        }
    }

    /// Makes a grant that allows less than another one, or the same.
    pub fn share(&mut self, parent: u64, rules: &[u8]) -> Result<u64, Failure> {
        let old = self.find_grant(parent).ok_or(Failure::Unreachable)?;
        let rules = Rules::parse(rules).ok_or(Failure::BadArgument)?;
        if !old.rules.cover(&rules) {
            return Err(Failure::NotAllowed);
        }
        self.add_grant(parent, rules)
    }

    fn add_grant(&mut self, parent: u64, rules: Rules) -> Result<u64, Failure> {
        let mut free = self.grants.iter_mut().filter(|grant| grant.id == 0);
        let place = free.next().ok_or(Failure::TooManyOpen)?;
        let id = self.next_grant;
        self.next_grant += 1;
        *place = Grant { id, parent, rules };
        Ok(id)
    }

    fn find_grant(&self, id: u64) -> Option<&Grant> {
        self.grants.iter().find(|grant| id != 0 && grant.id == id)
    }

    pub fn has_grant(&self, id: u64) -> bool {
        self.find_grant(id).is_some()
    }

    /// Ends a grant, everything made from it, and the connections of those.
    pub fn remove_grant(&mut self, id: u64) {
        if id == 0 {
            return;
        }
        for grant in self.grants.iter_mut().filter(|grant| grant.id == id) {
            *grant = Grant::FREE;
        }
        for client in 0..MAX_CLIENTS {
            if self.clients[client].grant == id {
                self.disconnect(client);
            }
        }
        // A grant is always newer than the one it's from, so this ends.
        while let Some(child) = self.grants.iter().find(|g| g.id != 0 && g.parent == id) {
            self.remove_grant(child.id);
        }
    }

    // Connections.

    pub fn connect(&mut self, client: usize, grant: u64) -> Result<(), Failure> {
        if !self.has_grant(grant) {
            return Err(Failure::Unreachable);
        }
        self.disconnect(client);
        self.clients[client].grant = grant;
        Ok(())
    }

    pub fn is_connected(&self, client: usize) -> bool {
        self.clients[client].grant != 0
    }

    pub fn disconnect(&mut self, client: usize) {
        for i in 0..MAX_QUESTIONS {
            self.forget_question(client, i);
        }
        self.clients[client] = Client::NEW;
        for stream in 0..MAX_STREAMS {
            if self.streams[stream]
                .as_ref()
                .is_some_and(|s| s.owner == Some(client))
            {
                self.let_go(stream);
            }
        }
        for ping in &mut self.pings {
            if ping.is_some_and(|ping| ping.client == client) {
                *ping = None;
            }
        }
    }

    /// Whether to tell a program that something happened. Asking changes that.
    pub fn take_news(&mut self, client: usize) -> bool {
        core::mem::take(&mut self.clients[client].news)
    }

    fn rules(&self, client: usize) -> Rules {
        self.find_grant(self.clients[client].grant)
            .map_or(Rules::NONE, |grant| grant.rules)
    }

    fn may_reach(&self, client: usize, address: Ipv4Addr, port: Option<u16>) -> bool {
        let mut known = self.clients[client].known.iter().flatten();
        self.rules(client).allow_address(address, port)
            || known.any(|&(other, rule)| other == address && allows_port(rule, port))
    }

    /// Whether there is a network, or could be one soon.
    fn check_online(&self) -> Result<(), Failure> {
        if self.settings.is_some() {
            Ok(())
        } else if self.card != Card::Missing && self.now < self.started + OFFLINE_AFTER {
            Err(Failure::NotYet)
        } else {
            Err(Failure::Offline)
        }
    }

    pub fn settings(&self) -> Option<Settings> {
        self.settings
    }

    // Names.

    pub fn resolve(&mut self, client: usize, name: &[u8]) -> Result<Addresses, Failure> {
        let name = str::from_utf8(name).ok().filter(|name| is_name(name));
        let name = name.ok_or(Failure::BadArgument)?;
        if !self.rules(client).allow_name(name) {
            return Err(Failure::NotAllowed);
        }
        let place = self.find_question(client, name);
        let state = self.clients[client].questions[place].as_ref();
        match state.map(|question| &question.state) {
            Some(Answer::Here(result)) => {
                let result = *result;
                self.clients[client].questions[place] = None;
                return self.use_addresses(client, name, result?);
            }
            Some(Answer::Unasked) => {
                if let Err(failure) = self.check_online() {
                    if failure != Failure::NotYet {
                        self.clients[client].questions[place] = None;
                    }
                    return Err(failure);
                }
                self.needs_neighbors = true;
                let dns = self.sockets.get_mut::<dns::Socket>(self.dns);
                let query = dns.start_query(self.interface.context(), name, DnsQueryType::A);
                let Ok(query) = query else {
                    self.clients[client].questions[place] = None;
                    return Err(Failure::BadArgument);
                };
                if let Some(question) = &mut self.clients[client].questions[place] {
                    question.state = Answer::Asked(query);
                    question.since = self.now;
                }
            }
            _ => {}
        }
        Err(Failure::NotYet)
    }

    /// Where the question about a name is. If it's a new one, it can take the place of the
    /// oldest. Several threads of a program can look up names at the same time.
    fn find_question(&mut self, client: usize, name: &str) -> usize {
        let questions = &self.clients[client].questions;
        let is_it = |question: &Question| {
            let is_old = matches!(question.state, Answer::Here(_))
                && self.now >= question.since + ANSWER_FOR;
            is_same_name(question.name(), name) && !is_old
        };
        let mut places = questions.iter();
        if let Some(place) = places.position(|q| q.as_ref().is_some_and(is_it)) {
            return place;
        }
        let since = |place: &usize| questions[*place].as_ref().map_or(0, |q| q.since + 1);
        let place = (0..MAX_QUESTIONS).min_by_key(since).unwrap_or(0);
        self.forget_question(client, place);
        let mut question = Question {
            name: [0; MAX_NAME],
            length: name.len(),
            since: self.now,
            state: Answer::Unasked,
        };
        question.name[..name.len()].copy_from_slice(name.as_bytes());
        self.clients[client].questions[place] = Some(question);
        place
    }

    /// Leaves out what the program may not reach, and remembers the rest.
    fn use_addresses(
        &mut self,
        client: usize,
        name: &str,
        found: Addresses,
    ) -> Result<Addresses, Failure> {
        let rules = self.rules(client);
        let mut usable = Addresses::default();
        for address in found.iter() {
            if is_public(address) {
                let client = &mut self.clients[client];
                for port in rules.ports_of(name) {
                    let new = Some((address, port));
                    if !client.known.contains(&new) {
                        client.known[client.next_known] = new;
                        client.next_known = (client.next_known + 1) % MAX_KNOWN;
                    }
                }
            } else if !rules.allow_some_port(address) {
                continue;
            }
            usable.add(address);
        }
        if usable == Addresses::default() {
            return Err(if found == usable {
                Failure::NotFound
            } else {
                Failure::Private
            });
        }
        Ok(usable)
    }

    fn forget_question(&mut self, client: usize, place: usize) {
        if let Some(question) = self.clients[client].questions[place].take()
            && let Answer::Asked(query) = question.state
        {
            self.sockets
                .get_mut::<dns::Socket>(self.dns)
                .cancel_query(query);
        }
    }

    fn look_for_answers(&mut self) {
        let dns = self.sockets.get_mut::<dns::Socket>(self.dns);
        for client in self.clients.iter_mut() {
            for question in client.questions.iter_mut().flatten() {
                let Answer::Asked(query) = question.state else {
                    continue;
                };
                let result = match dns.get_query_result(query) {
                    Err(GetQueryResultError::Pending) => continue,
                    Err(GetQueryResultError::Failed) => {
                        let late = self.now >= question.since + NAME_TIMEOUT;
                        Err(if late {
                            Failure::TimedOut
                        } else {
                            Failure::NotFound
                        })
                    }
                    Ok(found) => {
                        let mut addresses = Addresses::default();
                        for address in found {
                            let IpAddress::Ipv4(address) = address;
                            addresses.add(address);
                        }
                        Ok(addresses)
                    }
                };
                question.state = Answer::Here(result);
                client.news = true;
            }
        }
    }

    // Streams.

    /// Starts to open one, and returns its number.
    pub fn open(&mut self, client: usize, to: Ipv4Addr, port: u16) -> Result<usize, Failure> {
        if port == 0 || to.is_unspecified() || to.is_broadcast() || to.is_multicast() {
            return Err(Failure::BadArgument);
        }
        if !self.may_reach(client, to, Some(port)) {
            return Err(Failure::NotAllowed);
        }
        self.check_online()?;
        self.needs_neighbors = true;
        let own = self.streams.iter().flatten();
        let own = own.filter(|s| s.owner == Some(client));
        if own.count() >= MAX_STREAMS_EACH {
            return Err(Failure::TooManyOpen);
        }
        let local = self.new_port();
        // One that is done, or the one that has been delivering the rest for longest.
        let all = self.streams.iter_mut().enumerate();
        let all = all.filter_map(|(i, stream)| Some((i, stream.as_mut()?)));
        let free = all.filter(|(_, stream)| stream.owner.is_none());
        let best = free.min_by_key(|(_, stream)| {
            let socket = self.sockets.get::<tcp::Socket>(stream.socket);
            (socket.is_open(), stream.since)
        });
        let (number, stream) = best.ok_or(Failure::TooManyOpen)?;
        let socket = self.sockets.get_mut::<tcp::Socket>(stream.socket);
        socket.abort();
        socket
            .connect(self.interface.context(), (to, port), local)
            .map_err(|_| Failure::BadArgument)?;
        stream.owner = Some(client);
        stream.since = self.now;
        stream.answered = false;
        stream.seen = Seen::now(socket);
        stream.shown = 0;
        Ok(number)
    }

    /// One that no other stream uses.
    fn new_port(&mut self) -> u16 {
        loop {
            let port = self.next_port;
            self.next_port = port.checked_add(1).unwrap_or(FIRST_PORT);
            let mut streams = self.streams.iter().flatten();
            let used = streams.any(|stream| {
                let socket = self.sockets.get::<tcp::Socket>(stream.socket);
                socket.local_endpoint().is_some_and(|e| e.port == port)
            });
            if !used {
                return port;
            }
        }
    }

    /// Does something with a stream, after which its owner knows how it is.
    fn with<R>(
        &mut self,
        client: usize,
        number: u64,
        f: impl FnOnce(&mut tcp::Socket, &mut Stream) -> R,
    ) -> Result<R, Failure> {
        let place = usize::try_from(number).ok();
        let stream = place.and_then(|i| self.streams.get_mut(i)?.as_mut());
        let stream = stream.filter(|stream| stream.owner == Some(client));
        let stream = stream.ok_or(Failure::BadArgument)?;
        let socket = self.sockets.get_mut::<tcp::Socket>(stream.socket);
        let result = f(socket, stream);
        stream.seen = Seen::now(socket);
        Ok(result)
    }

    /// Returns [`flags`], or why it failed.
    pub fn state(&mut self, client: usize, number: u64) -> Result<u64, Failure> {
        let now = self.now;
        self.with(client, number, |socket, stream| {
            if !stream.answered {
                return Err(why(socket, stream, now));
            }
            Ok(open_flags(socket))
        })?
        .or_else(|failure| match failure {
            Failure::NotYet => Ok(0),
            failure => Err(failure),
        })
    }

    pub fn send(&mut self, client: usize, number: u64, data: &[u8]) -> Result<usize, Failure> {
        let now = self.now;
        self.with(client, number, |socket, stream| {
            match socket.send_slice(data) {
                Ok(0) if !data.is_empty() => Err(Failure::NotYet),
                Ok(count) => Ok(count),
                Err(tcp::SendError::InvalidState) => Err(why(socket, stream, now)),
            }
        })?
    }

    /// Passes up to `room` bytes to `put`, in one or two parts, each with where it goes.
    /// Returns how many, which is 0 at the end.
    pub fn receive(
        &mut self,
        client: usize,
        number: u64,
        room: usize,
        mut put: impl FnMut(usize, &[u8]),
    ) -> Result<usize, Failure> {
        if room == 0 {
            return Err(Failure::BadArgument);
        }
        let now = self.now;
        self.with(client, number, |socket, stream| {
            let mut count = 0;
            // What waits can go on at the start of the buffer.
            for _ in 0..2 {
                let result = socket.recv(|data| {
                    let data = &data[..data.len().min(room - count)];
                    put(count, data);
                    (data.len(), data.len())
                });
                count += match result {
                    Ok(more) => more,
                    Err(_) if count > 0 => 0,
                    Err(tcp::RecvError::Finished) => return Ok(0),
                    Err(tcp::RecvError::InvalidState) => return Err(why(socket, stream, now)),
                };
            }
            match count {
                0 => Err(Failure::NotYet),
                count => Ok(count),
            }
        })?
    }

    /// Nothing more follows from this side.
    pub fn finish(&mut self, client: usize, number: u64) -> Result<(), Failure> {
        self.with(client, number, |socket, _| {
            if socket.state() == tcp::State::SynSent {
                return Err(Failure::NotYet);
            }
            socket.close();
            Ok(())
        })?
    }

    pub fn close(&mut self, client: usize, number: u64) -> Result<(), Failure> {
        self.with(client, number, |_, _| ())?;
        self.let_go(number as usize);
        Ok(())
    }

    /// Delivers the rest, but for nobody.
    fn let_go(&mut self, number: usize) {
        let Some(stream) = &mut self.streams[number] else {
            return;
        };
        let socket = self.sockets.get_mut::<tcp::Socket>(stream.socket);
        if socket.can_recv() {
            // The other side should learn that nobody read all of it.
            socket.abort();
        } else {
            socket.close();
        }
        stream.owner = None;
        stream.since = self.now;
        stream.shown = 0;
    }

    // Memory for them.

    /// Which room to add with [`Self::add_room`] before the next [`Self::open`], if all
    /// streams are in use. Without it, that has to end one that only delivers the rest.
    pub fn needs_room(&self) -> Option<usize> {
        let mut streams = self.streams.iter().flatten();
        if streams.any(|stream| self.is_unused(stream)) {
            return None;
        }
        (0..MAX_ROOMS).find(|room| self.streams[room * STREAMS_IN_ROOM].is_none())
    }

    fn is_unused(&self, stream: &Stream) -> bool {
        let socket = self.sockets.get::<tcp::Socket>(stream.socket);
        // After the end, it still has an address until the other side knows.
        stream.owner.is_none() && !socket.is_open() && socket.local_endpoint().is_none()
    }

    /// Adds streams with this memory. The room must be new, or one that
    /// [`Self::take_room`] returned.
    pub fn add_room(&mut self, room: usize, buffers: &'a mut Room) {
        let places = self.streams[room * STREAMS_IN_ROOM..].iter_mut();
        for (place, StreamBuffers { receive, send }) in places.zip(buffers) {
            assert!(place.is_none());
            let receive = tcp::SocketBuffer::new(&mut receive[..]);
            let mut socket = tcp::Socket::new(receive, tcp::SocketBuffer::new(&mut send[..]));
            socket.set_timeout(Some(Duration::from_millis(STREAM_TIMEOUT)));
            socket.set_congestion_control(tcp::CongestionControl::Reno);
            // Programs that send a little at a time, such as browsers, turn this off anyway.
            // It would hold back the second half of a question until the first one arrived.
            socket.set_nagle_enabled(false);
            let seen = Seen::now(&socket);
            *place = Some(Stream {
                socket: self.sockets.add(socket),
                owner: None,
                since: self.now,
                answered: false,
                seen,
                shown: 0,
            });
        }
    }

    /// Takes away a room that nobody used for a while. Nothing uses its memory any more.
    /// The first one stays.
    pub fn take_room(&mut self) -> Option<usize> {
        let is_idle = |stream: &Stream| self.is_unused(stream) && self.now >= stream.since + LINGER;
        let room = (1..MAX_ROOMS).find(|room| {
            let streams = &self.streams[room * STREAMS_IN_ROOM..][..STREAMS_IN_ROOM];
            streams.iter().all(|s| s.as_ref().is_some_and(is_idle))
        })?;
        for place in &mut self.streams[room * STREAMS_IN_ROOM..][..STREAMS_IN_ROOM] {
            if let Some(stream) = place.take() {
                self.sockets.remove(stream.socket);
            }
        }
        Some(room)
    }

    /// Calls `f` with the program, the number and the new state of each stream that
    /// changed. That's for [`net_protocol::MAX_STATES`].
    pub fn take_states(&mut self, mut f: impl FnMut(usize, usize, u8)) {
        for (number, stream) in self.streams.iter_mut().enumerate() {
            let Some(stream) = stream else {
                continue;
            };
            let Some(owner) = stream.owner else {
                continue;
            };
            let socket = self.sockets.get::<tcp::Socket>(stream.socket);
            let state = match socket.state() {
                _ if stream.answered => (flags::KNOWN | open_flags(socket)) as u8,
                tcp::State::SynSent => flags::KNOWN as u8,
                // The program has to ask why.
                _ => 0,
            };
            if state != stream.shown {
                stream.shown = state;
                f(owner, number, state);
            }
        }
    }

    fn look_at_streams(&mut self) {
        for stream in self.streams.iter_mut().flatten() {
            let socket = self.sockets.get_mut::<tcp::Socket>(stream.socket);
            let Some(owner) = stream.owner else {
                if socket.is_open() && self.now >= stream.since + LINGER {
                    socket.abort();
                }
                continue;
            };
            let seen = Seen::now(socket);
            if !matches!(seen.state, tcp::State::Closed | tcp::State::SynSent) {
                stream.answered = true;
            }
            if seen != stream.seen {
                stream.seen = seen;
                self.clients[owner].news = true;
            }
        }
    }

    // Pings.

    pub fn ping(
        &mut self,
        client: usize,
        to: Ipv4Addr,
        number: u16,
        data: &[u8],
    ) -> Result<(), Failure> {
        if data.len() > MAX_PING || to.is_unspecified() || to.is_broadcast() || to.is_multicast() {
            return Err(Failure::BadArgument);
        }
        if !self.may_reach(client, to, None) {
            return Err(Failure::NotAllowed);
        }
        self.check_online()?;
        self.needs_neighbors = true;
        let socket = self.sockets.get_mut::<icmp::Socket>(self.icmp);
        let repr = Icmpv4Repr::EchoRequest {
            ident: self.ping_id,
            seq_no: self.next_ping,
            data,
        };
        let place = socket.send(repr.buffer_len(), to.into());
        let place = place.map_err(|_| Failure::TooManyOpen)?;
        repr.emit(
            &mut Icmpv4Packet::new_unchecked(place),
            &ChecksumCapabilities::default(),
        );
        // Takes the place of the oldest one, if there is no other.
        let oldest = self.pings.iter_mut();
        let oldest = oldest.min_by_key(|ping| ping.map_or(0, |ping| ping.since + 1));
        if let Some(place) = oldest {
            *place = Some(Ping {
                client,
                to,
                number,
                sequence: self.next_ping,
                since: self.now,
            });
        }
        self.next_ping = self.next_ping.wrapping_add(1);
        Ok(())
    }

    pub fn pong(&mut self, client: usize) -> Result<Pong, Failure> {
        self.clients[client].pong.take().ok_or(Failure::NotYet)
    }

    fn look_for_pongs(&mut self) {
        let socket = self.sockets.get_mut::<icmp::Socket>(self.icmp);
        while let Ok((data, from)) = socket.recv() {
            let IpAddress::Ipv4(from) = from;
            let Ok(packet) = Icmpv4Packet::new_checked(data) else {
                continue;
            };
            let Ok(Icmpv4Repr::EchoReply {
                ident,
                seq_no,
                data,
            }) = Icmpv4Repr::parse(&packet, &ChecksumCapabilities::default())
            else {
                continue;
            };
            let is_it = |ping: &Ping| ping.sequence == seq_no && ping.to == from;
            let mut pings = self.pings.iter_mut();
            if ident == self.ping_id
                && let Some(place) = pings.find(|ping| ping.as_ref().is_some_and(is_it))
                && let Some(ping) = place.take()
                && self.now < ping.since + PING_TIMEOUT
            {
                let client = &mut self.clients[ping.client];
                client.pong = Some(Pong {
                    from,
                    number: ping.number,
                    time: self.now - ping.since,
                    length: data.len(),
                });
                client.news = true;
            }
        }
    }

    // The network itself.

    fn tell_all(&mut self) {
        for client in self.clients.iter_mut() {
            client.news |= client.grant != 0;
        }
    }

    fn look_for_settings(&mut self) {
        let event = self.sockets.get_mut::<dhcpv4::Socket>(self.dhcp).poll();
        let settings = match event {
            None => return,
            Some(dhcpv4::Event::Deconfigured) => None,
            Some(dhcpv4::Event::Configured(config)) => {
                let mut servers = [IpAddress::Ipv4(Ipv4Addr::UNSPECIFIED); 3];
                let mut count = 0;
                for (place, server) in servers.iter_mut().zip(&config.dns_servers) {
                    *place = IpAddress::Ipv4(*server);
                    count += 1;
                }
                let address: Ipv4Cidr = config.address;
                let nowhere = Ipv4Addr::UNSPECIFIED;
                let settings = Settings {
                    address: address.address(),
                    prefix: address.prefix_len(),
                    router: config.router.unwrap_or(nowhere),
                    names: config.dns_servers.first().copied().unwrap_or(nowhere),
                };
                self.sockets
                    .get_mut::<dns::Socket>(self.dns)
                    .update_servers(&servers[..count]);
                Some(settings)
            }
        };
        self.use_settings(settings);
    }

    fn use_settings(&mut self, settings: Option<Settings>) {
        self.interface.update_ip_addrs(|all| {
            all.clear();
            if let Some(settings) = &settings {
                let address = Ipv4Cidr::new(settings.address, settings.prefix);
                let _ = all.push(IpCidr::Ipv4(address));
            }
        });
        let routes = self.interface.routes_mut();
        routes.remove_default_ipv4_route();
        if let Some(settings) = &settings
            && !settings.router.is_unspecified()
        {
            let _ = routes.add_default_ipv4_route(settings.router);
        }
        if settings.is_none() {
            // It takes a while again to get a new one.
            self.started = self.now;
        }
        self.settings = settings;
        // The interface forgot them too.
        self.asked_neighbors = None;
        self.tell_all();
    }

    /// Asks for the hardware addresses of the router and the server for names, both at once.
    /// smoltcp only asks when it has a packet for one of them, and then for nobody else for
    /// a second. So the first connection after a break would wait that long: it needs the
    /// server and then the router.
    fn ask_neighbors(&mut self, device: &mut impl Device) {
        let Some(settings) = self.settings else {
            return;
        };
        let is_known = |asked| self.now < asked + NEIGHBORS_FOR;
        if !core::mem::take(&mut self.needs_neighbors) || self.asked_neighbors.is_some_and(is_known)
        {
            return;
        }
        self.asked_neighbors = Some(self.now);
        let HardwareAddress::Ethernet(own) = self.interface.hardware_addr();
        for neighbor in [settings.router, settings.names] {
            if neighbor.is_unspecified() {
                continue;
            }
            // If there is no room, smoltcp still asks on its own.
            let Some(token) = device.transmit(instant(self.now)) else {
                return;
            };
            let question = ArpRepr::EthernetIpv4 {
                operation: ArpOperation::Request,
                source_hardware_addr: own,
                source_protocol_addr: settings.address,
                target_hardware_addr: EthernetAddress::BROADCAST,
                target_protocol_addr: neighbor,
            };
            token.consume(
                EthernetFrame::<&[u8]>::buffer_len(question.buffer_len()),
                |data| {
                    let mut frame = EthernetFrame::new_unchecked(data);
                    frame.set_src_addr(own);
                    frame.set_dst_addr(EthernetAddress::BROADCAST);
                    frame.set_ethertype(EthernetProtocol::Arp);
                    question.emit(&mut ArpPacket::new_unchecked(frame.payload_mut()));
                },
            );
        }
    }

    /// Handles packets, and everything whose time has come. Returns after how many
    /// milliseconds it has to run again, even if nothing happens.
    pub fn poll(&mut self, device: &mut impl Device, now: u64) -> Option<u64> {
        self.now = now;
        if self.card != Card::Here {
            return self.wait_for_network();
        }
        let time = instant(now);
        self.interface.poll_maintenance(time);
        let mut packets = 0;
        while packets < PACKETS_AT_ONCE
            && self
                .interface
                .poll_ingress_single(time, device, &mut self.sockets)
                != PollIngressSingleResult::None
        {
            packets += 1;
        }
        self.ask_neighbors(device);
        for _ in 0..PACKETS_AT_ONCE {
            if self.interface.poll_egress(time, device, &mut self.sockets) == PollResult::None {
                break;
            }
        }
        self.look_for_settings();
        self.look_for_answers();
        self.look_for_pongs();
        self.look_at_streams();
        let offline = self.wait_for_network();
        if packets == PACKETS_AT_ONCE {
            return Some(0);
        }
        let next = self.interface.poll_delay(time, &self.sockets);
        let next = next.map(|delay| delay.total_millis());
        next.into_iter().chain(offline).min()
    }

    /// Tells everyone once there is no point in waiting any longer. Returns when that is.
    fn wait_for_network(&mut self) -> Option<u64> {
        let starting = self.check_online() == Err(Failure::NotYet);
        if core::mem::replace(&mut self.starting, starting) && !starting {
            self.tell_all();
        }
        starting.then(|| (self.started + OFFLINE_AFTER).saturating_sub(self.now))
    }
}

impl Seen {
    fn now(socket: &tcp::Socket) -> Self {
        Self {
            state: socket.state(),
            received: socket.recv_queue(),
            can_send: socket.can_send(),
        }
    }
}

fn open_flags(socket: &tcp::Socket) -> u64 {
    let can_receive = socket.can_recv() || !socket.may_recv();
    let can_send = socket.can_send() || !socket.may_send();
    flags::OPEN
        | if can_receive { flags::CAN_RECEIVE } else { 0 }
        | if can_send { flags::CAN_SEND } else { 0 }
}

/// Why a stream can't go on.
fn why(socket: &tcp::Socket, stream: &Stream, now: u64) -> Failure {
    match socket.state() {
        tcp::State::SynSent => Failure::NotYet,
        _ if stream.answered => Failure::Broken,
        _ if now >= stream.since + STREAM_TIMEOUT => Failure::TimedOut,
        tcp::State::Closed => Failure::Refused,
        // It answered just now.
        _ => Failure::NotYet,
    }
}

fn instant(now: u64) -> Instant {
    Instant::from_millis(now as i64)
}
