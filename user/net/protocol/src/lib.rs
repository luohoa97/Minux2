//! The numbers that programs and the network service agree on. `rt::network` explains
//! how they fit together, and calls the service.

#![no_std]
#![forbid(unsafe_code)]

use abi::{Error, FRAME_SIZE};
use core::net::Ipv4Addr;

/// On a grant: starts a connection. A notification must come along, for news, and so
/// that the service can tell when the program is gone. Returns an endpoint for the
/// calls below.
pub const CONNECT: u64 = 1;
/// On a grant: makes another one. A frame must come along that starts with the rules,
/// and the word is how long they are. The new grant works until the memory of that
/// frame is freed, or the first grant stops working.
pub const SHARE: u64 = 2;
/// Only for init, on the capability with the [`ROOT`] badge: makes a grant. The words
/// are the rules, with zeros at the end.
pub const GRANT: u64 = 3;

/// On a connection, like everything from here on: returns one more frame of the
/// buffer, up to [`BUFFER_FRAMES`]. The other calls need all of them. After those comes one
/// that the program can only read, with [`MAX_STATES`] bytes.
pub const FRAME: u64 = 16;
/// The word is the length of a name. Returns how many addresses it has, and then those,
/// two in each word. Repeat the call until it returns something else than
/// [`Failure::NotYet`].
pub const RESOLVE: u64 = 17;
/// Words: an address and a port. Starts to open a stream, and returns its number.
pub const OPEN: u64 = 18;
/// Words: a stream. Returns its [`flags`].
pub const STATE: u64 = 19;
/// Words: a stream, and how many bytes. Returns how many it took.
pub const SEND: u64 = 20;
/// Words: a stream, and how many bytes there is room for. Returns how many there were,
/// which is 0 only at the end.
pub const RECEIVE: u64 = 21;
/// Words: a stream. Nothing more follows on this side.
pub const FINISH: u64 = 22;
/// Words: a stream. The service still delivers what was sent.
pub const CLOSE: u64 = 23;
/// Words: an address, a number and how many bytes to send along.
pub const PING: u64 = 24;
/// Returns the next answer to a [`PING`]: the address, the number, how long it took in
/// milliseconds, and how many bytes came back.
pub const PONG: u64 = 25;
/// Returns this computer's address, how many bits of it are the network's, the router
/// and a server for names. All are 0 without a network.
pub const ADDRESS: u64 = 26;

/// The badge of the capability that may use [`GRANT`]. Only init has it.
pub const ROOT: u64 = u64::MAX;

pub const BUFFER_FRAMES: u64 = 8;
/// With the one for states.
pub const ALL_FRAMES: u64 = BUFFER_FRAMES + 1;
/// How many streams have a byte with their [`flags`], so that a program can look without a
/// call. The service changes it before it sends the notification for that. Those of other
/// programs are 0.
pub const MAX_STATES: usize = 256;
pub const BUFFER_SIZE: usize = (BUFFER_FRAMES * FRAME_SIZE) as usize;
pub const MAX_NAME: usize = 253;
/// How long the rules of a grant can be.
pub const MAX_RULES: usize = 1024;
/// The same for [`GRANT`].
pub const MAX_ROOT_RULES: usize = 32;
/// How many addresses [`RESOLVE`] returns at most.
pub const MAX_ADDRESSES: usize = 4;
/// How many bytes a [`PING`] can have.
pub const MAX_PING: usize = 1400;

/// What a stream can do, as bits.
pub mod flags {
    /// The other side answered.
    pub const OPEN: u64 = 1 << 0;
    /// [`super::RECEIVE`] returns something, or the end.
    pub const CAN_RECEIVE: u64 = 1 << 1;
    pub const CAN_SEND: u64 = 1 << 2;
    /// Only in the byte that programs can look at, where 0 means to ask with
    /// [`super::STATE`]. That also says why a stream failed.
    pub const KNOWN: u64 = 1 << 3;
}

/// Why something failed. These are the labels of replies, and 0 means that it worked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u64)]
pub enum Failure {
    /// Try again after the next notification.
    NotYet = 1,
    /// The grant doesn't cover this.
    NotAllowed = 2,
    /// The name leads only to private addresses, and the grant doesn't cover those.
    Private = 3,
    /// Nothing has that name.
    NotFound = 4,
    /// There is no network card, or nobody gives out addresses.
    Offline = 5,
    /// The other computer said no.
    Refused = 6,
    /// The other computer doesn't answer.
    TimedOut = 7,
    /// The other side ended the stream in the middle.
    Broken = 8,
    /// Too many programs or streams.
    TooManyOpen = 9,
    /// This includes numbers that aren't open.
    BadArgument = 10,
    /// The service is gone, or the grant doesn't work any more.
    Unreachable = 11,
}

pub const OK: u64 = 0;

impl Failure {
    pub const fn from_label(label: u64) -> Self {
        match label {
            1 => Self::NotYet,
            2 => Self::NotAllowed,
            3 => Self::Private,
            4 => Self::NotFound,
            5 => Self::Offline,
            6 => Self::Refused,
            7 => Self::TimedOut,
            8 => Self::Broken,
            9 => Self::TooManyOpen,
            10 => Self::BadArgument,
            _ => Self::Unreachable,
        }
    }

    /// For people.
    pub const fn text(self) -> &'static str {
        match self {
            Self::NotYet => "it isn't ready yet",
            Self::NotAllowed => "this program may not reach that",
            Self::Private => "that name leads into a private network",
            Self::NotFound => "nothing has that name",
            Self::Offline => "there is no network",
            Self::Refused => "the other computer refused",
            Self::TimedOut => "no answer",
            Self::Broken => "the other computer hung up",
            Self::TooManyOpen => "too many connections",
            Self::BadArgument => "that makes no sense",
            Self::Unreachable => "the network service is gone",
        }
    }
}

/// A dot at the end of a name changes nothing.
pub fn without_dot(name: &str) -> &str {
    name.strip_suffix('.').unwrap_or(name)
}

/// Whether this can be the name of a host. The last part can't be a number, because
/// some programs would read all of it as an address.
pub fn is_name(name: &str) -> bool {
    let name = without_dot(name);
    let is_part = |part: &str| {
        let allowed = |c: u8| c.is_ascii_alphanumeric() || c == b'-' || c == b'_';
        (1..=63).contains(&part.len()) && part.bytes().all(allowed)
    };
    let last = name.rsplit('.').next().unwrap_or("");
    name.len() < MAX_NAME
        && name.split('.').all(is_part)
        && !last.bytes().all(|c| c.is_ascii_digit())
}

/// Finds the host in an argument of a program, such as `example.com` or
/// `http://example.com:8080/page`. The result is also the rule for only that host. It's
/// never one for more, whatever someone types.
pub fn host_in(argument: &str) -> Option<&str> {
    let rest = argument
        .split_once("://")
        .map_or(argument, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit('@').next()?;
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host, None),
    };
    let is_host = name.parse::<Ipv4Addr>().is_ok() || is_name(name);
    let is_port = port.is_none_or(|port| port.parse::<u16>().is_ok_and(|port| port != 0));
    // An option has no host, and this word is a rule for everything public.
    (is_host && is_port && !argument.starts_with('-') && name != "internet").then_some(host)
}

/// The other form of a host from [`host_in`]: with `www.` in front, or without if it has
/// that. Most web sites send people from one to the other. The result is what to put in
/// front, and the rest. Whoever has the shorter name also decides about the longer one.
pub fn www_form(host: &str) -> Option<(&'static str, &str)> {
    const WWW: &str = "www.";
    let (name, _) = host.split_once(':').unwrap_or((host, ""));
    // An address has no other form.
    if !is_name(name) {
        return None;
    }
    let is_long = name
        .get(..WWW.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(WWW));
    let (before, short) = match is_long {
        true => ("", &name[WWW.len()..]),
        false => (WWW, name),
    };
    // Something like `com` isn't a web site.
    let is_site = is_name(short) && without_dot(short).contains('.');
    (is_site && before.len() + short.len() < MAX_NAME)
        .then(|| (before, &host[if is_long { WWW.len() } else { 0 }..]))
}

impl From<Error> for Failure {
    fn from(_: Error) -> Self {
        Self::Unreachable
    }
}
