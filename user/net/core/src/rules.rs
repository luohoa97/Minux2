//! Which hosts a program may reach. `rt::network` describes the text.

use core::net::Ipv4Addr;
use net_protocol::{MAX_RULES, is_name, without_dot};

/// Networks that aren't the public internet, with the length of their prefix.
const SPECIAL: [([u8; 4], u8); 15] = [
    ([0, 0, 0, 0], 8),
    ([10, 0, 0, 0], 8),
    ([100, 64, 0, 0], 10),
    ([127, 0, 0, 0], 8),
    ([169, 254, 0, 0], 16),
    ([172, 16, 0, 0], 12),
    ([192, 0, 0, 0], 24),
    ([192, 0, 2, 0], 24),
    ([192, 88, 99, 0], 24),
    ([192, 168, 0, 0], 16),
    ([198, 18, 0, 0], 15),
    ([198, 51, 100, 0], 24),
    ([203, 0, 113, 0], 24),
    ([224, 0, 0, 0], 4),
    ([240, 0, 0, 0], 4),
];

/// A range of addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Range {
    start: u32,
    prefix: u8,
}

impl Range {
    /// Nothing if the prefix is too long, or there are bits after it.
    fn new(start: Ipv4Addr, prefix: u8) -> Option<Self> {
        let start = start.to_bits();
        (prefix <= 32 && start & !mask(prefix) == 0).then_some(Self { start, prefix })
    }

    fn contains(self, address: Ipv4Addr) -> bool {
        address.to_bits() & mask(self.prefix) == self.start
    }

    fn covers(self, other: Self) -> bool {
        self.prefix <= other.prefix && other.start & mask(self.prefix) == self.start
    }

    fn is_public(self) -> bool {
        !SPECIAL.iter().any(|&(start, prefix)| {
            let special = Self {
                start: u32::from_be_bytes(start),
                prefix,
            };
            special.covers(self) || self.covers(special)
        })
    }
}

fn mask(prefix: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(prefix)).unwrap_or(0)
}

/// Whether an address belongs to the public internet.
pub fn is_public(address: Ipv4Addr) -> bool {
    Range::new(address, 32).is_some_and(Range::is_public)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hosts<'a> {
    Everything,
    Internet,
    Name(&'a str),
    Range(Range),
}

/// One rule. Without a port, it allows all of them, and to ping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rule<'a> {
    hosts: Hosts<'a>,
    port: Option<u16>,
}

pub fn is_same_name(a: &str, b: &str) -> bool {
    without_dot(a).eq_ignore_ascii_case(without_dot(b))
}

impl<'a> Rule<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let (hosts, port) = match text.split_once(':') {
            Some((hosts, port)) => {
                let port = port.parse().ok().filter(|port| *port != 0)?;
                (hosts, Some(port))
            }
            None => (text, None),
        };
        let hosts = match hosts {
            "*" | "internet" if port.is_some() => return None,
            "*" => Hosts::Everything,
            "internet" => Hosts::Internet,
            _ => match hosts.split_once('/') {
                Some((start, prefix)) => {
                    Hosts::Range(Range::new(start.parse().ok()?, prefix.parse().ok()?)?)
                }
                None => match hosts.parse() {
                    Ok(address) => Hosts::Range(Range::new(address, 32)?),
                    Err(_) if is_name(hosts) => Hosts::Name(hosts),
                    Err(_) => return None,
                },
            },
        };
        Some(Self { hosts, port })
    }

    fn covers(&self, other: &Self) -> bool {
        let hosts = match (self.hosts, other.hosts) {
            (Hosts::Everything, _) => true,
            (Hosts::Internet, Hosts::Internet | Hosts::Name(_)) => true,
            (Hosts::Internet, Hosts::Range(range)) => range.is_public(),
            (Hosts::Name(a), Hosts::Name(b)) => is_same_name(a, b),
            (Hosts::Range(a), Hosts::Range(b)) => a.covers(b),
            _ => false,
        };
        hosts && (self.port.is_none() || self.port == other.port)
    }
}

/// The rules of one grant.
#[derive(Clone, Copy)]
pub struct Rules {
    text: [u8; MAX_RULES],
    length: usize,
}

impl Rules {
    /// They allow nothing.
    pub const NONE: Self = Self {
        text: [0; MAX_RULES],
        length: 0,
    };

    /// Nothing if any rule makes no sense, or if there are none.
    pub fn parse(text: &[u8]) -> Option<Self> {
        let mut rules = Self::NONE;
        rules.text.get_mut(..text.len())?.copy_from_slice(text);
        rules.length = text.len();
        let mut parts = str::from_utf8(text).ok()?.split(' ');
        parts
            .all(|part| Rule::parse(part).is_some())
            .then_some(rules)
    }

    pub fn as_str(&self) -> &str {
        str::from_utf8(&self.text[..self.length]).unwrap_or("")
    }

    fn iter(&self) -> impl Iterator<Item = Rule<'_>> {
        self.as_str().split(' ').filter_map(Rule::parse)
    }

    /// Whether the others allow nothing that these don't.
    pub fn cover(&self, others: &Self) -> bool {
        others
            .iter()
            .all(|other| self.iter().any(|rule| rule.covers(&other)))
    }

    /// Whether a program may reach an address, whatever name it has. Without a port,
    /// that's to ping.
    pub fn allow_address(&self, address: Ipv4Addr, port: Option<u16>) -> bool {
        self.iter().any(|rule| {
            let hosts = match rule.hosts {
                Hosts::Everything => true,
                Hosts::Internet => is_public(address),
                Hosts::Range(range) => range.contains(address),
                Hosts::Name(_) => false,
            };
            hosts && allows_port(rule.port, port)
        })
    }

    /// Whether some port is allowed there.
    pub fn allow_some_port(&self, address: Ipv4Addr) -> bool {
        self.iter().any(|rule| match rule.hosts {
            Hosts::Everything => true,
            Hosts::Internet => is_public(address),
            Hosts::Range(range) => range.contains(address),
            Hosts::Name(_) => false,
        })
    }

    /// Whether a program may ask for the addresses of a name.
    pub fn allow_name(&self, name: &str) -> bool {
        self.iter().any(|rule| match rule.hosts {
            Hosts::Everything | Hosts::Internet => true,
            Hosts::Name(allowed) => is_same_name(allowed, name),
            Hosts::Range(_) => false,
        })
    }

    /// The ports of the rules for exactly this name.
    pub fn ports_of<'a>(&'a self, name: &'a str) -> impl Iterator<Item = Option<u16>> + 'a {
        self.iter().filter_map(move |rule| match rule.hosts {
            Hosts::Name(allowed) if is_same_name(allowed, name) => Some(rule.port),
            _ => None,
        })
    }
}

/// Whether a rule with one port, or all, allows another, or to ping.
pub fn allows_port(rule: Option<u16>, port: Option<u16>) -> bool {
    rule.is_none() || rule == port
}
