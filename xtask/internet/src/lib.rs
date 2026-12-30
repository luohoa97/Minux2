//! A tiny internet for tests, so that they need no real one and always see the same.
//! It gives out addresses, knows a few names, answers pings and has a web server at
//! every address, also with encryption. It can also lose packets and send nonsense.

#![forbid(unsafe_code)]

pub mod registry;
mod secure;
mod store;

use secure::Secure;
pub use secure::authority;

use smoltcp::{
    iface::{Config, Interface, SocketHandle, SocketSet},
    phy::{self, Device, DeviceCapabilities, Medium},
    socket::{tcp, udp},
    time::{Duration, Instant},
    wire::{
        DhcpMessageType, DhcpPacket, DhcpRepr, EthernetAddress, IpCidr, IpEndpoint, Ipv4Address,
    },
};
use std::{
    collections::{HashMap, VecDeque},
    sync::OnceLock,
};

/// The router, which does everything.
pub const ROUTER: Ipv4Address = Ipv4Address::new(10, 0, 2, 2);
/// Answers questions about names. It isn't the router, as in QEMU's own network.
pub const NAMES: Ipv4Address = Ipv4Address::new(10, 0, 2, 3);
/// What the only computer in this network gets.
pub const GUEST: Ipv4Address = Ipv4Address::new(10, 0, 2, 15);
/// Where `example.com` is.
pub const EXAMPLE: Ipv4Address = Ipv4Address::new(93, 184, 216, 34);
/// The second address of `two.example.com`.
pub const OTHER: Ipv4Address = Ipv4Address::new(93, 184, 216, 35);
/// Nobody answers there.
pub const SILENT: Ipv4Address = Ipv4Address::new(93, 184, 216, 99);

/// What the web server sends for `/`.
pub const HELLO: &str = "Hello from a tiny internet!\n";
/// How long `/large` is. Byte `i` is `i % 251`.
pub const LARGE: usize = 300_000;

/// A web page with a style and a picture from other hosts, and a link that leads to
/// [`NEXT`].
const PAGE: &str = r#"<!DOCTYPE html>
<html><head><title>A tiny page</title>
<link rel="stylesheet" href="http://two.example.com/style.css"></head>
<body><h1>Hello from a tiny page!</h1>
<p>It has <b>bold</b> and <i>slanted</i> text, a style and a picture.</p>
<p><img src="http://two.example.com/picture.gif" width="100" height="100"></p>
<p><a class="big" href="https://www.example.com/next">The next page</a></p>
</body></html>
"#;
/// The page after that, whose style and form are its own.
const NEXT: &str = r#"<!DOCTYPE html>
<html><head><title>The next page</title></head>
<body style="background: #205030; color: white"><h1>This one is encrypted</h1>
<p>And you can go back.</p></body></html>
"#;
/// Too long for a window.
const LONG: &str = r#"<!DOCTYPE html>
<html><head><title>A long page</title></head>
<body style="background: #203050; color: white"><h1>Look below</h1>
<p><img src="/picture.jpg" width="200" height="200"></p>
<div style="height: 1500px"></div>
<div style="height: 1500px; background: #a04080">Here is the end.</div></body></html>
"#;
const STYLE: &str = "body { background: #ffe0a0 } .big { display: block; background: #3060c0; \
    color: white; padding: 20px; width: 300px }\n";
/// A page with links to files.
const FILES: &str = r#"<!DOCTYPE html>
<html><head><title>Files</title><link rel="stylesheet" href="/style.css"></head>
<body><h1>Files</h1>
<p><a class="big" href="/hello%20you.zip">Fine</a></p>
<p><a class="big" href="/sneaky.zip">Evil</a></p>
<p><a class="big" href="/cut.zip">Cut off</a></p>
<p><a class="big" href="/large.zip">Large</a></p>
</body></html>
"#;
/// A page that wants to show files of whoever looks at it: one of the browser's own, with no
/// ending in its name, and a directory.
const LOCAL: &str = r#"<!DOCTYPE html>
<html><head><title>Local</title></head><body style="background: #203050">
<iframe src="file:///var/home/me/.netsurf/a" width="300" height="200"></iframe>
<iframe src="file:///usr/share/fonts" width="300" height="200"></iframe>
</body></html>
"#;
/// One red pixel.
const PICTURE: &[u8] =
    b"GIF89a\x01\0\x01\0\x80\0\0\xe0\x20\x30\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

/// A page with many files from three hosts, as most pages have.
fn many() -> String {
    let mut page = "<!DOCTYPE html>\n<html><head><title>Many files</title>\n".to_owned();
    for i in 0..3 {
        page += &format!(
            "<link rel=\"stylesheet\" href=\"https://styles.example.com/many/{i}.css\">\n"
        );
    }
    page += "</head><body><h1>Many files</h1>\n<p>";
    for i in 0..30 {
        let host = ["www", "pictures"][i % 2];
        page += &format!(
            "<img src=\"https://{host}.example.com/many/{i}.jpg\" width=\"60\" height=\"60\">\n"
        );
    }
    page += "<img src=\"https://pictures.example.com/many/large.jpg\" width=\"60\" height=\"60\">";
    page + "</p></body></html>\n"
}

/// A page with as many tags as a long article.
fn busy() -> String {
    let mut page = LONG.split_once("<p>").expect("it has some").0.to_owned();
    for i in 0..300 {
        page += "<p>";
        for j in 0..20 {
            page += &format!("<b>{i}</b> <a href=\"/{j}\">{j}</a> ");
        }
        page += "</p>\n";
    }
    page + "</body></html>\n"
}

/// More files, by their paths.
static MORE: OnceLock<HashMap<String, Vec<u8>>> = OnceLock::new();

/// Adds files to every host. This only works once.
pub fn add_files(files: Vec<(String, Vec<u8>)>) {
    MORE.set(files.into_iter().collect())
        .expect("nobody added files before");
}

/// How to make things harder.
#[derive(Clone, Copy, Default)]
pub struct Trouble {
    /// Loses one of so many packets, in both directions together. 0 loses none.
    pub lose_one_of: usize,
    /// Sends broken packets in between.
    pub nonsense: bool,
    /// How long everything beyond the router takes there and back, in milliseconds.
    pub delay: u64,
}

/// What `name` leads to, or nothing if there is no such name.
fn addresses(name: &str) -> Option<&'static [Ipv4Address]> {
    Some(match name {
        "example.com" => &[EXAMPLE],
        name if secure::knows(name) => &[EXAMPLE],
        "two.example.com" => &[EXAMPLE, OTHER],
        "silent.example.com" => &[SILENT],
        // Someone points their name into the private network.
        "private.example.com" => &[ROUTER],
        _ => return None,
    })
}

const ADDRESS: EthernetAddress = EthernetAddress([0x52, 0x55, 10, 0, 2, 2]);
const VISITORS: usize = 32;

/// The packets on the wire.
#[derive(Default)]
struct Wire {
    to_router: VecDeque<Vec<u8>>,
    to_guest: VecDeque<Vec<u8>>,
    /// Those that are still on their way, and when they arrive.
    late: VecDeque<(u64, Vec<u8>)>,
}

struct Visitor {
    socket: SocketHandle,
    port: u16,
    /// Only on the port for that.
    secure: Option<Secure>,
    request: Vec<u8>,
    /// What to send.
    out: Vec<u8>,
    /// Whether nothing else comes after that.
    done: bool,
    /// Waits for another request after the answer.
    stays: bool,
    /// Hangs up in the middle.
    rude: bool,
    /// Hangs up without saying over TLS that this was all.
    curt: bool,
}

pub struct Internet {
    interface: Interface,
    sockets: SocketSet<'static>,
    wire: Wire,
    dhcp: SocketHandle,
    names: SocketHandle,
    visitors: Vec<Visitor>,
    trouble: Trouble,
    now: u64,
    packets: usize,
    visits: usize,
    /// See [`registry::answer`].
    updates: usize,
    /// How many times a guest asked for the address of anything.
    pub questions: usize,
}

impl Internet {
    pub fn new(trouble: Trouble) -> Self {
        let mut wire = Wire::default();
        let mut interface = Interface::new(Config::new(ADDRESS.into()), &mut wire, Instant::ZERO);
        interface.update_ip_addrs(|all| {
            for address in [ROUTER, NAMES] {
                all.push(IpCidr::new(address.into(), 24))
                    .expect("there is room");
            }
        });
        interface
            .routes_mut()
            .add_default_ipv4_route(ROUTER)
            .expect("there is room");
        // Every address in the world.
        interface.set_any_ip(true);
        let mut sockets = SocketSet::new(Vec::new());
        let mut listen = |port| {
            let buffer =
                || udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 16], vec![0; 16 << 10]);
            let mut socket = udp::Socket::new(buffer(), buffer());
            socket.bind(port).expect("it's a new socket");
            sockets.add(socket)
        };
        let (dhcp, names) = (listen(67), listen(53));
        let visitors = (0..2 * VISITORS).map(|i| {
            let buffer = || tcp::SocketBuffer::new(vec![0; 256 << 10]);
            let mut socket = tcp::Socket::new(buffer(), buffer());
            // Real servers start faster than smoltcp does when it's careful. But it has to
            // be, if packets get lost.
            if trouble.lose_one_of == 0 {
                socket.set_congestion_control(tcp::CongestionControl::None);
            }
            Visitor {
                socket: sockets.add(socket),
                port: if i < VISITORS { 80 } else { 443 },
                secure: None,
                request: Vec::new(),
                out: Vec::new(),
                done: false,
                stays: false,
                rude: false,
                curt: false,
            }
        });
        let visitors = visitors.collect();
        Self {
            interface,
            sockets,
            wire,
            dhcp,
            names,
            visitors,
            trouble,
            now: 0,
            packets: 0,
            visits: 0,
            updates: 0,
            questions: 0,
        }
    }

    /// Whether this one gets lost.
    fn loses(&mut self) -> bool {
        self.packets += 1;
        let n = self.trouble.lose_one_of;
        n != 0 && self.packets.is_multiple_of(n)
    }

    /// Takes a packet from the guest.
    pub fn send(&mut self, packet: Vec<u8>) {
        let to_nobody =
            packet.get(12..14) == Some(&[8, 0]) && packet.get(30..34) == Some(&SILENT.octets()[..]);
        if !self.loses() && !to_nobody {
            self.wire.to_router.push_back(packet);
        }
    }

    /// Returns a packet for the guest.
    pub fn receive(&mut self) -> Option<Vec<u8>> {
        loop {
            let late = &mut self.wire.late;
            let packet = match late.pop_front_if(|(due, _)| *due <= self.now) {
                Some((_, packet)) => packet,
                None => self.wire.to_guest.pop_front()?,
            };
            if !self.loses() {
                return Some(packet);
            }
        }
    }

    /// Answers everything. Call this now and then, with the time in milliseconds.
    pub fn poll(&mut self, now: u64) {
        self.now = now;
        let now = Instant::from_millis(now as i64);
        self.interface.poll(now, &mut self.wire, &mut self.sockets);
        self.give_addresses();
        self.answer_questions();
        for visitor in &mut self.visitors {
            visitor.serve(
                self.sockets.get_mut(visitor.socket),
                &mut self.visits,
                &mut self.updates,
            );
        }
        self.interface.poll(now, &mut self.wire, &mut self.sockets);
        if self.trouble.delay > 0 {
            let due = self.now + self.trouble.delay;
            let is_far = |packet: &Vec<u8>| packet[12..14] == [8, 0];
            let all = core::mem::take(&mut self.wire.to_guest);
            let (far, near): (VecDeque<_>, _) = all.into_iter().partition(is_far);
            self.wire.to_guest = near;
            self.wire
                .late
                .extend(far.into_iter().map(|packet| (due, packet)));
        }
        if self.trouble.nonsense && self.packets.is_multiple_of(5) {
            self.packets += 1;
            self.send_nonsense();
        }
    }

    fn give_addresses(&mut self) {
        let socket = self.sockets.get_mut::<udp::Socket>(self.dhcp);
        while let Ok((data, _)) = socket.recv() {
            let Ok(packet) = DhcpPacket::new_checked(data) else {
                continue;
            };
            let Ok(request) = DhcpRepr::parse(&packet) else {
                continue;
            };
            let message_type = match request.message_type {
                DhcpMessageType::Discover => DhcpMessageType::Offer,
                DhcpMessageType::Request => DhcpMessageType::Ack,
                _ => continue,
            };
            let reply = DhcpRepr {
                message_type,
                transaction_id: request.transaction_id,
                secs: 0,
                client_hardware_address: request.client_hardware_address,
                client_ip: Ipv4Address::UNSPECIFIED,
                your_ip: GUEST,
                server_ip: ROUTER,
                router: Some(ROUTER),
                subnet_mask: Some(Ipv4Address::new(255, 255, 255, 0)),
                relay_agent_ip: Ipv4Address::UNSPECIFIED,
                broadcast: false,
                requested_ip: None,
                client_identifier: None,
                server_identifier: Some(ROUTER),
                parameter_request_list: None,
                dns_servers: Some([NAMES].into_iter().collect()),
                max_size: None,
                lease_duration: Some(3600),
                renew_duration: None,
                rebind_duration: None,
                additional_options: &[],
            };
            let mut bytes = vec![0; reply.buffer_len()];
            reply
                .emit(&mut DhcpPacket::new_unchecked(&mut bytes))
                .expect("the reply makes sense");
            let everyone = IpEndpoint::new(Ipv4Address::BROADCAST.into(), 68);
            let _ = socket.send_slice(&bytes, everyone);
        }
    }

    fn answer_questions(&mut self) {
        let socket = self.sockets.get_mut::<udp::Socket>(self.names);
        while let Ok((data, from)) = socket.recv() {
            let Some((name, end)) = question(data) else {
                continue;
            };
            self.questions += 1;
            let found = addresses(&name);
            let all = found.unwrap_or_default();
            // The same question, as an answer from a server that asks others.
            let mut reply = data[..2].to_vec();
            reply.extend([0x81, if found.is_some() { 0x80 } else { 0x83 }]);
            reply.extend([0, 1, 0, all.len() as u8, 0, 0, 0, 0]);
            reply.extend(&data[12..end]);
            for address in all {
                // The name from byte 12 on, an address, for a minute.
                reply.extend([0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
                reply.extend(address.octets());
            }
            let _ = socket.send_slice(&reply, from);
        }
    }

    /// Packets that are cut off, or lie about how long they are.
    fn send_nonsense(&mut self) {
        let mut ip = [0; 34];
        ip[..6].fill(0xff);
        ip[6..12].copy_from_slice(&ADDRESS.0);
        ip[12..14].copy_from_slice(&[8, 0]);
        ip[14] = 0x4f;
        ip[16..18].fill(0xff);
        ip[23] = 6;
        ip[26..30].copy_from_slice(&EXAMPLE.octets());
        ip[30..34].copy_from_slice(&GUEST.octets());
        let mut arp = ip;
        arp[12..14].copy_from_slice(&[8, 6]);
        for packet in [&ip[..], &ip[..20], &arp, &[0xff; 60], &[0; 1514]] {
            self.wire.to_guest.push_back(packet.to_vec());
        }
    }
}

/// The name in a question, and where the question ends.
fn question(data: &[u8]) -> Option<(String, usize)> {
    let mut parts = Vec::new();
    let mut at = 12;
    loop {
        let length = usize::from(*data.get(at)?);
        let part = data.get(at + 1..at + 1 + length)?;
        at += 1 + length;
        if length == 0 {
            break;
        }
        parts.push(str::from_utf8(part).ok()?.to_lowercase());
    }
    // It must ask for an address.
    let is_address = data.get(at..at + 4)? == [0, 1, 0, 1];
    is_address.then(|| (parts.join("."), at + 4))
}

impl Visitor {
    fn serve(&mut self, socket: &mut tcp::Socket, visits: &mut usize, updates: &mut usize) {
        if !socket.is_open() {
            self.secure = (self.port == 443).then(Secure::new);
            self.request.clear();
            self.out.clear();
            self.done = false;
            self.stays = false;
            self.rude = false;
            self.curt = false;
            socket.abort();
            socket.set_timeout(Some(Duration::from_secs(20)));
            socket.listen(self.port).expect("it's closed");
            return;
        }
        if self.stays && !socket.may_recv() {
            // The other side hung up.
            self.done = true;
        }
        if !self.done {
            let _ = socket.recv(|data| {
                match &mut self.secure {
                    None => self.request.extend_from_slice(data),
                    Some(secure) => {
                        let fine = secure.receive(data, &mut self.request, &mut self.out);
                        self.done = !fine;
                    }
                }
                (data.len(), ())
            });
            if self.request.ends_with(b"\r\n\r\n") {
                let request = core::mem::take(&mut self.request);
                let answer = self.answer(&String::from_utf8_lossy(&request), visits, updates);
                match &mut self.secure {
                    None => self.out.extend(answer),
                    Some(secure) => {
                        let says_so = !self.rude && !self.curt && !self.stays;
                        secure.send(&answer, says_so, &mut self.out);
                    }
                }
                self.done = !self.stays;
            }
        }
        if let Ok(sent) = socket.send_slice(&self.out) {
            self.out.drain(..sent);
        }
        if self.done && self.out.is_empty() {
            if !self.rude {
                socket.close();
            } else if socket.send_queue() == 0 {
                socket.abort();
            }
        }
    }

    fn answer(&mut self, request: &str, visits: &mut usize, updates: &mut usize) -> Vec<u8> {
        let path = request.split(' ').nth(1).unwrap_or("");
        let host = request.lines().find_map(|line| line.strip_prefix("Host: "));
        // Fish's version is part of the path.
        let is_help = host == Some("fishshell.com") && path.starts_with("/docs/");
        if let Some(answer) = registry::answer(path, request, updates) {
            let registry::Answer {
                status,
                body,
                is_cut,
            } = answer;
            self.rude = is_cut;
            let length = body.len() + if is_cut { 100 } else { 0 };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            return [head.into_bytes(), body].concat();
        }
        if let Some((kind, body)) = store::answer(host, path) {
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            return [head.into_bytes(), body].concat();
        }
        // Some have another header after the status.
        let (status, body) = match path {
            "/" => ("200 OK", HELLO.into()),
            "/host" => ("200 OK", host.unwrap_or("nobody").into()),
            "/large" => ("200 OK", (0..LARGE).map(|i| (i % 251) as u8).collect()),
            // Made with Info-ZIP's `zip`: a directory with two files, one of them compressed.
            "/example.zip" => ("200 OK", include_bytes!("example.zip").to_vec()),
            // The same files, from `tar c album | xz -9`.
            "/example.tar.xz" => ("200 OK", include_bytes!("example.tar.xz").to_vec()),
            // Its names lead out of the directory where it's unpacked, except for `good`.
            "/evil.zip" => ("200 OK", include_bytes!("evil.zip").to_vec()),
            "/visits" => {
                *visits += 1;
                ("200 OK", visits.to_string().into())
            }
            "/rude" => ("200 OK", b"This ends in the mid".to_vec()),
            "/moved" => ("301 Moved\r\nLocation: http://example.com/", Vec::new()),
            "/safe" => ("301 Moved\r\nLocation: https://example.com/", Vec::new()),
            "/www" => (
                "301 Moved\r\nLocation: https://www.example.com/curt",
                b"It's over there\n".to_vec(),
            ),
            "/bare" => ("301 Moved\r\nLocation: https://example.com/", Vec::new()),
            "/curt" => ("200 OK", b"This is all there is\n".to_vec()),
            "/patient" => ("200 OK", b"This is all, and I'll wait\n".to_vec()),
            "/page" => ("200 OK", PAGE.into()),
            "/next" | "/next?A_b" => ("200 OK", NEXT.into()),
            "/long" => ("200 OK", LONG.into()),
            "/local" => ("200 OK", LOCAL.into()),
            _ if is_help => ("200 OK", NEXT.into()),
            "/style.css" => ("200 OK", STYLE.into()),
            "/picture.gif" => ("200 OK", PICTURE.into()),
            "/picture.jpg" => ("200 OK", include_bytes!("picture.jpg").into()),
            // Like a web host that keeps large files on another server.
            "/releases/hop-2.hatpak" => (
                "302 Found\r\nLocation: https://www.example.com/storage/hop-2.hatpak",
                Vec::new(),
            ),
            "/away" => ("302 Found\r\nLocation: http://two.example.com/", Vec::new()),
            "/files" => ("200 OK", FILES.into()),
            "/hello%20you.zip" => ("200 OK", b"This is a file\n".to_vec()),
            // Its name leads out of the directory, and hides itself.
            "/sneaky.zip" => (
                "200 OK\r\nContent-Disposition: attachment; filename=\"../.config/.evil.zip\"",
                b"This one is evil\n".to_vec(),
            ),
            // The first promises more than it sends, and then hangs up politely.
            "/cut.zip" | "/large.zip" => (
                "200 OK",
                (0..LARGE).map(|i| b'a' + (i % 23) as u8).collect(),
            ),
            "/many" => ("200 OK", many().into()),
            "/busy" => ("200 OK", busy().into()),
            "/many/large.jpg" => {
                // What follows the end of a picture means nothing.
                let mut picture = include_bytes!("picture.jpg").to_vec();
                picture.resize(LARGE, 0);
                ("200 OK", picture)
            }
            many if many.starts_with("/many/") && many.ends_with(".css") => {
                ("200 OK", STYLE.repeat(100).into())
            }
            many if many.starts_with("/many/") => {
                let mut picture = include_bytes!("picture.jpg").to_vec();
                picture.resize(15_000, 0);
                ("200 OK", picture)
            }
            _ if let Some(file) = MORE.get().and_then(|more| more.get(path)) => {
                ("200 OK", file.clone())
            }
            _ => ("404 Not Found", b"There is nothing here\n".to_vec()),
        };
        self.rude = path == "/rude";
        self.stays = path.starts_with("/many") || path == "/patient";
        self.curt = matches!(path, "/www" | "/curt");
        let kind = match path {
            _ if is_help => "text/html",
            "/page" | "/busy" | "/long" | "/local" | "/next" | "/next?A_b" => "text/html",
            "/many" | "/files" => "text/html",
            path if path.ends_with(".zip") => "application/zip",
            path if path.ends_with(".css") => "text/css",
            path if path.ends_with(".gif") => "image/gif",
            path if path.ends_with(".jpg") => "image/jpeg",
            _ => "text/plain",
        };
        let is_cut = self.rude || path == "/cut.zip";
        let length = body.len() + if is_cut { 100 } else { 0 };
        let connection = if self.stays { "keep-alive" } else { "close" };
        let head = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {length}\r\nConnection: {connection}\r\n\r\n"
        );
        [head.into_bytes(), body].concat()
    }
}

impl Device for Wire {
    type RxToken<'a> = Incoming;
    type TxToken<'a> = Outgoing<'a>;

    fn receive(&mut self, _: Instant) -> Option<(Incoming, Outgoing<'_>)> {
        let packet = self.to_router.pop_front()?;
        Some((Incoming(packet), Outgoing(&mut self.to_guest)))
    }

    fn transmit(&mut self, _: Instant) -> Option<Outgoing<'_>> {
        Some(Outgoing(&mut self.to_guest))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.max_transmission_unit = 1514;
        capabilities.medium = Medium::Ethernet;
        capabilities
    }
}

pub struct Incoming(Vec<u8>);

impl phy::RxToken for Incoming {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}

pub struct Outgoing<'a>(&'a mut VecDeque<Vec<u8>>);

impl phy::TxToken for Outgoing<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, length: usize, f: F) -> R {
        let mut packet = vec![0; length];
        let result = f(&mut packet);
        self.0.push_back(packet);
        result
    }
}
