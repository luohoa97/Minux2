//! How commands and answers look. Numbers have the highest byte first.

use crate::Problem;
use zeroize::Zeroizing;

/// No command or answer here is longer.
pub const MAX: usize = 256;
/// The first two bytes say whether there are passwords, then come the length and the code.
pub const HEAD: usize = 10;

const WITHOUT_PASSWORDS: u16 = 0x8001;
const WITH_PASSWORDS: u16 = 0x8002;

pub mod code {
    pub const NV_UNDEFINE_SPACE: u32 = 0x122;
    pub const HIERARCHY_CHANGE_AUTH: u32 = 0x129;
    pub const NV_DEFINE_SPACE: u32 = 0x12a;
    pub const NV_WRITE: u32 = 0x137;
    pub const DICTIONARY_ATTACK_PARAMETERS: u32 = 0x13a;
    pub const STARTUP: u32 = 0x144;
    pub const SHUTDOWN: u32 = 0x145;
    pub const NV_READ: u32 = 0x14e;
    pub const GET_CAPABILITY: u32 = 0x17a;
}

pub mod handle {
    /// Whoever owns the computer. Only its operating system can use the chip, so there is no
    /// password for that.
    pub const OWNER: u32 = 0x4000_0001;
    /// Changes how wrong answers count.
    pub const LOCKOUT: u32 = 0x4000_000a;
    /// Says that a password follows as it is.
    pub const PASSWORD: u32 = 0x4000_0009;
}

pub mod error {
    pub const INITIALIZE: u32 = 0x100;
    pub const NV_UNINITIALIZED: u32 = 0x14a;
    pub const NV_SPACE: u32 = 0x14b;
    pub const NV_DEFINED: u32 = 0x14c;
    pub const HANDLE: u32 = 0x8b;
    pub const AUTH_FAIL: u32 = 0x8e;
    pub const BAD_AUTH: u32 = 0xa2;
    pub const YIELDED: u32 = 0x908;
    pub const TESTING: u32 = 0x90a;
    pub const NV_RATE: u32 = 0x920;
    pub const LOCKOUT: u32 = 0x921;
    pub const RETRY: u32 = 0x922;

    /// Leaves out which part of the command it's about, which some have.
    pub fn plain(result: u32) -> u32 {
        const HAS_PART: u32 = 1 << 7;
        match result & HAS_PART {
            0 => result,
            _ => result & 0xbf,
        }
    }
}

/// A command. Everything here is short, so nothing is checked for room but by the array.
pub struct Command {
    bytes: Zeroizing<[u8; MAX]>,
    length: usize,
}

impl Command {
    pub fn new(code: u32) -> Self {
        let new = Self {
            bytes: Zeroizing::new([0; MAX]),
            length: 0,
        };
        // The length comes last.
        new.u16(WITHOUT_PASSWORDS).u32(0).u32(code)
    }

    fn add(mut self, bytes: &[u8]) -> Self {
        self.bytes[self.length..][..bytes.len()].copy_from_slice(bytes);
        self.length += bytes.len();
        self
    }

    pub fn u16(self, value: u16) -> Self {
        self.add(&value.to_be_bytes())
    }

    pub fn u32(self, value: u32) -> Self {
        self.add(&value.to_be_bytes())
    }

    /// Bytes, and before them how many there are.
    pub fn sized(self, bytes: &[u8]) -> Self {
        self.u16(bytes.len() as u16).add(bytes)
    }

    /// The password for the first handle. It comes after all handles, and before the rest.
    pub fn password(mut self, password: &[u8]) -> Self {
        self.bytes[..2].copy_from_slice(&WITH_PASSWORDS.to_be_bytes());
        // There is no nonce and there are no attributes.
        let this = self.u32(9 + password.len() as u32).u32(handle::PASSWORD);
        this.u16(0).add(&[0]).sized(password)
    }

    pub fn finish(mut self) -> Self {
        let length = self.length as u32;
        self.bytes[2..6].copy_from_slice(&length.to_be_bytes());
        self
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}

/// Reads an answer from its start.
pub struct Reader<'a>(pub &'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], Problem> {
        let (part, rest) = self.0.split_at_checked(count).ok_or(Problem::Broken)?;
        self.0 = rest;
        Ok(part)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Problem> {
        self.take(N)?.try_into().map_err(|_| Problem::Broken)
    }

    pub fn u8(&mut self) -> Result<u8, Problem> {
        self.array().map(|[byte]| byte)
    }

    pub fn u16(&mut self) -> Result<u16, Problem> {
        self.array().map(u16::from_be_bytes)
    }

    pub fn u32(&mut self) -> Result<u32, Problem> {
        self.array().map(u32::from_be_bytes)
    }

    pub fn sized(&mut self) -> Result<&'a [u8], Problem> {
        let length = self.u16()?;
        self.take(length.into())
    }
}
