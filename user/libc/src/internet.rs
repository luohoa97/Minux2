//! Streams to other computers, and the addresses of names. The network service does
//! the work, see [`rt::network`].
//!
//! It works after [`use_network`], and reaches only what that grant covers. There is
//! no other way out: without a grant, or a yes from the user, everything here fails.

use crate::{
    Local, bus,
    compositor::Client,
    descriptors::{Open, What, add_new, close, dup2, fail, get},
    events::{ERROR, HANG_UP, IN, OUT, wait, wait_until_ready},
    files::Failure,
    heap,
    lock::hold,
    news,
    posix::{EINVAL, set_errno},
    service, threads, wants,
};
use alloc::{boxed::Box, vec::Vec};
use core::{
    cell::{Cell, RefCell},
    ffi::{CStr, c_char},
    net::Ipv4Addr,
    ptr::{self, null_mut},
};
use rt::{
    Endpoint, clock,
    network::{self, Failure as Why, Network, flags},
};

/// Where the buffer goes that the program shares with the service. Nothing else in a
/// program uses this address, which is after the one for files.
const BUFFER: u64 = service::BUFFER_END;

/// How long to look for the address of a name, in milliseconds. The service gives up
/// before that.
const WAIT_FOR_NAME: u64 = 60_000;

pub const AF_INET: i32 = 2;
const SOCK_STREAM: i32 = 1;
const IPPROTO_TCP: i32 = 6;

struct Internet {
    network: Network,
}

static GRANT: Local<Option<Endpoint>> = Local::new(None);
static INTERNET: Local<Option<Internet>> = Local::new(None);

/// Lets C code reach what this grant covers. Call this after [`crate::init`].
pub fn use_network(grant: Endpoint) {
    GRANT.with(|this| *this = Some(grant));
}

/// Connects to the service first, if that didn't happen yet. If the program can ask the user
/// for the network, this does that before.
fn with<R>(f: impl FnOnce(&mut Internet) -> Result<R, Why>) -> Result<R, Why> {
    let grant = match GRANT.with(|grant| *grant) {
        Some(grant) => grant,
        None => {
            // Another thread can have got it in the meantime.
            let new = wants::network().map_err(|_| Why::NotAllowed)?;
            GRANT.with(|grant| {
                *grant = grant.or(new);
                grant.ok_or(Why::NotAllowed)
            })?
        }
    };
    INTERNET.with(|internet| {
        if internet.is_none() {
            let (space, memory) = heap::source();
            let news = news::notification()?;
            // SAFETY: nothing else uses these addresses. If it fails, the service or
            // the memory is gone, and it can only fail again.
            let network =
                unsafe { Network::connect(grant, (news, news::NETWORK), space, memory, BUFFER) }?;
            *internet = Some(Internet { network });
        }
        f(internet.as_mut().expect("it was just made"))
    })
}

/// What C code calls it.
fn reason(why: Why) -> Failure {
    match why {
        Why::NotYet => Failure::TryAgain,
        Why::NotAllowed | Why::Private => Failure::NotAllowed,
        Why::NotFound | Why::Unreachable => Failure::NoWay,
        Why::Offline => Failure::Offline,
        Why::Refused => Failure::Refused,
        Why::TimedOut => Failure::TimedOut,
        Why::Broken => Failure::Reset,
        Why::TooManyOpen => Failure::TooManyOpen,
        Why::BadArgument => Failure::BadArgument,
    }
}

/// Whether the service can have news.
pub fn is_used() -> bool {
    INTERNET.with(|internet| internet.is_some())
}

/// What `socket` returns. It leads nowhere before `connect`.
#[derive(Default)]
pub struct Stream {
    to: Cell<Option<(network::Stream, Address)>>,
    /// What was only looked at so far, with `MSG_PEEK`.
    ahead: RefCell<Vec<u8>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        if let Some((stream, _)) = self.to.get() {
            let _ = with(|internet| internet.network.close(stream));
        }
    }
}

impl Stream {
    fn stream(&self) -> Result<network::Stream, Failure> {
        let (stream, _) = self.to.get().ok_or(Failure::NotConnected)?;
        Ok(stream)
    }

    /// The service's [`flags`], or why it failed.
    fn state(&self) -> Result<u64, Failure> {
        let stream = self.stream()?;
        with(|internet| internet.network.state(stream)).map_err(reason)
    }

    pub fn ready(&self) -> u32 {
        let ahead = if self.ahead.borrow().is_empty() {
            0
        } else {
            IN
        };
        ahead | self.ready_there()
    }

    fn ready_there(&self) -> u32 {
        match self.state() {
            Ok(state) => {
                let bit = |flag, bit| if state & flag != 0 { bit } else { 0 };
                bit(flags::CAN_RECEIVE, IN) | bit(flags::CAN_SEND, OUT)
            }
            Err(Failure::NotConnected) => OUT | HANG_UP,
            Err(_) => IN | OUT | HANG_UP | ERROR,
        }
    }

    /// The number for `SO_ERROR`.
    pub fn error(&self) -> i32 {
        match self.state() {
            Ok(_) | Err(Failure::NotConnected) => 0,
            Err(why) => why as i32,
        }
    }

    fn connect(&self, open: &Open, to: Address) -> Result<(), Failure> {
        if self.to.get().is_some() {
            return match self.state()? & flags::OPEN {
                0 => Err(Failure::Already),
                _ => Err(Failure::Connected),
            };
        }
        let (address, port) = to.read()?;
        let stream = with(|internet| internet.network.open(address, port)).map_err(reason)?;
        self.to.set(Some((stream, to)));
        if open.is_impatient.get() {
            return Err(Failure::InProgress);
        }
        wait_until_ready(open, OUT)?;
        match self.state() {
            Ok(_) => Ok(()),
            Err(why) => {
                // Another try is fine.
                drop(Self {
                    to: Cell::new(self.to.take()),
                    ahead: RefCell::default(),
                });
                Err(why)
            }
        }
    }

    pub fn read(&self, open: &Open, to: &mut [u8], waits: bool) -> Result<usize, Failure> {
        let stream = self.stream()?;
        {
            let mut ahead = self.ahead.borrow_mut();
            if !ahead.is_empty() {
                let count = to.len().min(ahead.len());
                to[..count].copy_from_slice(&ahead[..count]);
                ahead.drain(..count);
                return Ok(count);
            }
        }
        repeat(open, IN, waits, || {
            with(|internet| internet.network.receive(stream, to))
        })
    }

    /// Like [`Self::read`], but the next one gets the same bytes again.
    pub fn peek(&self, open: &Open, to: &mut [u8], waits: bool) -> Result<usize, Failure> {
        if self.ahead.borrow().is_empty() {
            let count = self.read(open, to, waits)?;
            self.ahead.borrow_mut().extend_from_slice(&to[..count]);
            return Ok(count);
        }
        let ahead = self.ahead.borrow();
        let count = to.len().min(ahead.len());
        to[..count].copy_from_slice(&ahead[..count]);
        Ok(count)
    }

    pub fn write(&self, open: &Open, from: &[u8], waits: bool) -> Result<usize, Failure> {
        let stream = self.stream()?;
        repeat(open, OUT, waits, || {
            with(|internet| internet.network.send(stream, from))
        })
    }
}

/// Tries again until something can happen.
fn repeat(
    open: &Open,
    event: u32,
    waits: bool,
    mut call: impl FnMut() -> Result<usize, Why>,
) -> Result<usize, Failure> {
    loop {
        match call() {
            Err(Why::NotYet) if waits => wait_until_ready(open, event)?,
            result => return result.map_err(reason),
        }
    }
}

/// `struct sockaddr_in`. The port and the address are big endian.
#[derive(Clone, Copy)]
#[repr(C)]
struct Address {
    family: u16,
    port: [u8; 2],
    address: [u8; 4],
    unused: [u8; 8],
}

impl Address {
    fn new(address: Ipv4Addr, port: u16) -> Self {
        Self {
            family: AF_INET as u16,
            port: port.to_be_bytes(),
            address: address.octets(),
            unused: [0; 8],
        }
    }

    fn read(self) -> Result<(Ipv4Addr, u16), Failure> {
        if i32::from(self.family) != AF_INET {
            return Err(Failure::WrongFamily);
        }
        Ok((self.address.into(), u16::from_be_bytes(self.port)))
    }
}

/// `socket` for [`AF_INET`]. There are only streams.
pub fn socket(kind: i32, protocol: i32) -> i32 {
    const EPROTONOSUPPORT: i32 = 93;
    if GRANT.with(|grant| grant.is_none()) {
        return fail(Failure::NotAllowed);
    }
    if kind & 0xf != SOCK_STREAM || !matches!(protocol, 0 | IPPROTO_TCP) {
        return set_errno(EPROTONOSUPPORT);
    }
    add_new(What::Stream(Stream::default()), kind)
}

/// Runs only for a socket of this kind.
fn with_stream(number: i32, f: impl FnOnce(&Open, &Stream) -> Result<(), Failure>) -> i32 {
    let result = get(number).and_then(|open| match &open.what {
        What::Stream(stream) => f(&open, stream),
        _ => Err(Failure::NotSocket),
    });
    result.map_or_else(fail, |()| 0)
}

/// With an address on this computer, this leads to the compositor, if the program may
/// use it.
///
/// # Safety
/// `address` must have as many bytes as `length` says.
#[unsafe(no_mangle)]
unsafe extern "C" fn connect(number: i32, address: *const Address, length: u32) -> i32 {
    let _lock = hold();
    // A compositor's sockets are for listening, but it can also be on the bus.
    if bus::is_granted() && get(number).is_ok_and(|open| matches!(open.what, What::Listener)) {
        let client = add_new(What::Client(Client::default()), 0);
        if client < 0 || dup2(client, number) < 0 {
            return -1;
        }
        close(client);
    }
    if let Ok(open) = get(number)
        && let What::Client(client) = &open.what
    {
        // SAFETY: the caller guarantees it. The path is after the family, up to a zero.
        let path = unsafe {
            let all = core::slice::from_raw_parts(address.cast::<u8>(), length as usize);
            all.get(2..).unwrap_or(&[]).split(|byte| *byte == 0).next()
        };
        return client
            .connect(path.unwrap_or(&[]))
            .map_or_else(fail, |()| 0);
    }
    with_stream(number, |open, stream| {
        if (length as usize) < size_of::<Address>() {
            return Err(Failure::BadArgument);
        }
        // SAFETY: the caller guarantees it, and it was just checked. C code may have
        // it anywhere.
        stream.connect(open, unsafe { address.read_unaligned() })
    })
}

/// For another computer, only the end of what this side sends means anything.
#[unsafe(no_mangle)]
extern "C" fn shutdown(number: i32, how: i32) -> i32 {
    let _lock = hold();
    const SHUT_RD: i32 = 0;
    const SHUT_WR: i32 = 1;
    const SHUT_RDWR: i32 = 2;
    if !(SHUT_RD..=SHUT_RDWR).contains(&how) {
        return set_errno(EINVAL);
    }
    if let Ok(open) = get(number)
        && let What::Socket(socket) = &open.what
    {
        socket.shut(how != SHUT_WR, how != SHUT_RD);
        threads::changed();
        return 0;
    }
    with_stream(number, |_, stream| {
        let stream = stream.stream()?;
        if how == SHUT_RD {
            return Ok(());
        }
        with(|internet| internet.network.finish(stream)).map_err(reason)
    })
}

/// # Safety
/// `address` must have room for as many bytes as `length` says.
unsafe fn give_address(from: Address, address: *mut u8, length: *mut u32) {
    // SAFETY: the caller guarantees it.
    unsafe {
        let room = (length.read() as usize).min(size_of::<Address>());
        ptr::copy_nonoverlapping((&raw const from).cast(), address, room);
        length.write(size_of::<Address>() as u32);
    }
}

/// # Safety
/// As for [`give_address`].
#[unsafe(no_mangle)]
unsafe extern "C" fn getpeername(number: i32, address: *mut u8, length: *mut u32) -> i32 {
    let _lock = hold();
    with_stream(number, |_, stream| {
        let (_, peer) = stream.to.get().ok_or(Failure::NotConnected)?;
        // SAFETY: the caller guarantees it.
        unsafe { give_address(peer, address, length) };
        Ok(())
    })
}

/// The network service doesn't tell programs which address and port are theirs. So it's
/// the one that means nothing.
///
/// # Safety
/// As for [`give_address`].
#[unsafe(no_mangle)]
unsafe extern "C" fn getsockname(number: i32, address: *mut u8, length: *mut u32) -> i32 {
    let _lock = hold();
    with_stream(number, |_, _| {
        // SAFETY: the caller guarantees it.
        unsafe { give_address(Address::new(Ipv4Addr::UNSPECIFIED, 0), address, length) };
        Ok(())
    })
}

/// `struct addrinfo`.
#[repr(C)]
pub struct Info {
    flags: i32,
    family: i32,
    kind: i32,
    protocol: i32,
    length: u32,
    address: *mut Address,
    name: *mut c_char,
    next: *mut Info,
}

/// What `getaddrinfo` allocates for each address. C code only sees the first part.
#[repr(C)]
struct Found {
    info: Info,
    address: Address,
}

// Why `getaddrinfo` failed.
const EAI_BADFLAGS: i32 = -1;
const EAI_NONAME: i32 = -2;
const EAI_AGAIN: i32 = -3;
const EAI_FAMILY: i32 = -6;
const EAI_SOCKTYPE: i32 = -7;
const EAI_SERVICE: i32 = -8;
const EAI_MEMORY: i32 = -10;
/// Not in other C libraries: the program may not reach that.
const EAI_NOT_ALLOWED: i32 = -100;
const EAI_PRIVATE: i32 = -101;
const EAI_OFFLINE: i32 = -102;
const EAI_UNREACHABLE: i32 = -103;

fn code(why: Why) -> i32 {
    match why {
        Why::NotAllowed => EAI_NOT_ALLOWED,
        Why::Private => EAI_PRIVATE,
        Why::NotFound | Why::BadArgument => EAI_NONAME,
        Why::Offline => EAI_OFFLINE,
        Why::Unreachable => EAI_UNREACHABLE,
        _ => EAI_AGAIN,
    }
}

#[unsafe(no_mangle)]
extern "C" fn gai_strerror(code: i32) -> *const c_char {
    let text = match code {
        0 => c"Success",
        EAI_BADFLAGS => c"Those flags don't work here",
        EAI_NONAME => c"Nothing has that name",
        EAI_AGAIN => c"No answer",
        EAI_FAMILY => c"There is only IPv4",
        EAI_SOCKTYPE => c"There are only streams",
        EAI_SERVICE => c"No such port",
        EAI_MEMORY => c"Out of memory",
        EAI_NOT_ALLOWED => c"This program may not reach that",
        EAI_PRIVATE => c"That name leads into a private network",
        EAI_OFFLINE => c"There is no network",
        EAI_UNREACHABLE => c"The network service is gone",
        _ => c"Unknown error",
    };
    text.as_ptr()
}

/// Finds the addresses of a name. Names for ports work only for HTTP.
///
/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn getaddrinfo(
    name: *const c_char,
    port: *const c_char,
    hints: *const Info,
    result: *mut *mut Info,
) -> i32 {
    let _lock = hold();
    const AF_UNSPEC: i32 = 0;
    const AI_PASSIVE: i32 = 1;
    const AI_NUMERICHOST: i32 = 4;
    const AI_NUMERICSERV: i32 = 0x400;
    /// They change nothing where all addresses are IPv4.
    const HARMLESS: i32 = 0x8 | 0x10 | 0x20;

    // SAFETY: the caller guarantees it for all three.
    let (name, port, hints) = unsafe {
        let text = |text: *const c_char| (!text.is_null()).then(|| CStr::from_ptr(text));
        (text(name), text(port), hints.as_ref())
    };
    let (flags, family, kind) = hints.map_or((0, AF_UNSPEC, 0), |h| (h.flags, h.family, h.kind));
    if flags & !(AI_PASSIVE | AI_NUMERICHOST | AI_NUMERICSERV | HARMLESS) != 0 {
        return EAI_BADFLAGS;
    }
    if !matches!(family, AF_UNSPEC | AF_INET) {
        return EAI_FAMILY;
    }
    if !matches!(kind & 0xf, 0 | SOCK_STREAM) {
        return EAI_SOCKTYPE;
    }
    let port = match port.map(CStr::to_bytes) {
        None => 0,
        Some(b"http") if flags & AI_NUMERICSERV == 0 => 80,
        Some(b"https") if flags & AI_NUMERICSERV == 0 => 443,
        Some(text) => match str::from_utf8(text).map(str::parse) {
            Ok(Ok(port)) => port,
            _ => return EAI_SERVICE,
        },
    };
    // Nobody can listen, and a program can't reach its own computer.
    let Some(Ok(name)) = name.map(CStr::to_str) else {
        return EAI_NONAME;
    };
    let mut first = null_mut();
    let mut add = |address| {
        let info = Info {
            flags: 0,
            family: AF_INET,
            kind: SOCK_STREAM,
            protocol: IPPROTO_TCP,
            length: size_of::<Address>() as u32,
            address: null_mut(),
            name: null_mut(),
            next: first,
        };
        let address = Address::new(address, port);
        let found = Box::into_raw(Box::new(Found { info, address }));
        // SAFETY: it was just allocated, and nothing else refers to it.
        unsafe { (*found).info.address = &raw mut (*found).address };
        first = found.cast();
    };
    if let Ok(address) = name.parse() {
        add(address);
    } else if flags & AI_NUMERICHOST != 0 {
        return EAI_NONAME;
    } else {
        let look = || match with(|internet| internet.network.resolve(name)) {
            Err(Why::NotYet) => None,
            result => Some(result),
        };
        let found = wait(Some(clock() + WAIT_FOR_NAME), look, || None);
        let found = found.unwrap_or(Err(Why::TimedOut));
        match found {
            // Each goes before those that are there.
            Ok(found) => found.as_slice().iter().rev().copied().for_each(add),
            Err(why) => return code(why),
        }
    }
    if first.is_null() {
        return EAI_NONAME;
    }
    // SAFETY: the caller guarantees it.
    unsafe { result.write(first) };
    0
}

/// # Safety
/// `info` must be from [`getaddrinfo`], and nothing can use it any more.
#[unsafe(no_mangle)]
unsafe extern "C" fn freeaddrinfo(mut info: *mut Info) {
    while !info.is_null() {
        // SAFETY: that's how `getaddrinfo` made it.
        info = unsafe { Box::from_raw(info.cast::<Found>()) }.info.next;
    }
}
