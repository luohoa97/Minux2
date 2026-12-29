//! What a program finds in its memory when it starts: its arguments, its
//! environment and what its capabilities are called. Also what a program says it
//! needs before that. All of it is text, and only the capabilities themselves
//! let a program do anything.

#![no_std]

mod arguments;
mod environment;
mod needs;
mod path;
#[cfg(test)]
mod tests;
mod words;

pub use arguments::{Arguments, Mode};
pub use environment::Environment;
pub use needs::{DESKTOP_MEMORY, MAX_FILES, Needs, Network};
pub use path::Path;
pub use words::{Unclear, Words};

use core::ffi::CStr;

pub const SIZE: usize = 4096;

/// There is no room for all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Full;

// Every entry starts with one of these, and ends with a zero. After the last one
// is another zero.
const ARGUMENT: u8 = 1;
/// With a name, an equals sign and a value.
const VARIABLE: u8 = 2;
/// With the handle plus one, and a name.
const CAPABILITY: u8 = 3;

/// Comes before the name of a file, among the capabilities.
const FILE: &str = "file:";

/// Writes a start page.
pub struct Builder {
    bytes: [u8; SIZE],
    length: usize,
}

impl Default for Builder {
    fn default() -> Self {
        Self::new()
    }
}

impl Builder {
    pub const fn new() -> Self {
        Self {
            bytes: [0; SIZE],
            length: 0,
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    /// The text must not have zeros in it.
    fn add(&mut self, start: &[u8], text: &[&str]) -> Result<(), Full> {
        let texts = text.iter().map(|text| text.as_bytes());
        let old = self.length;
        for part in [start].into_iter().chain(texts) {
            let end = self.length + part.len();
            // One zero after this, and one after everything.
            if end + 2 > SIZE || part.contains(&0) {
                self.bytes[old..].fill(0);
                self.length = old;
                return Err(Full);
            }
            self.bytes[self.length..end].copy_from_slice(part);
            self.length = end;
        }
        self.length += 1;
        Ok(())
    }

    /// The first one is the program's name.
    pub fn argument(&mut self, text: &str) -> Result<(), Full> {
        self.add(&[ARGUMENT], &[text])
    }

    pub fn variable(&mut self, name: &str, value: &str) -> Result<(), Full> {
        self.add(&[VARIABLE], &[name, "=", value])
    }

    /// Says what the program's handle is for.
    pub fn capability(&mut self, name: &str, handle: u64) -> Result<(), Full> {
        let handle = u8::try_from(handle + 1).map_err(|_| Full)?;
        self.add(&[CAPABILITY, handle], &[name])
    }

    /// The same for a file. Programs find it with a prefix, so that no file can
    /// pass for something else.
    pub fn file(&mut self, name: &str, handle: u64) -> Result<(), Full> {
        let handle = u8::try_from(handle + 1).map_err(|_| Full)?;
        self.add(&[CAPABILITY, handle], &[FILE, name])
    }
}

/// Reads a start page.
#[derive(Clone, Copy)]
pub struct Page<'a>(&'a [u8]);

impl<'a> Page<'a> {
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    /// The rest of each entry of one kind.
    fn entries(self, kind: u8) -> impl Iterator<Item = &'a CStr> {
        let mut left = self.0;
        core::iter::from_fn(move || {
            loop {
                let (first, rest) = left.split_first().filter(|(first, _)| **first != 0)?;
                let text = CStr::from_bytes_until_nul(rest).ok()?;
                left = &rest[text.count_bytes() + 1..];
                if *first == kind {
                    return Some(text);
                }
            }
        })
    }

    /// The first one is the program's name.
    pub fn arguments(self) -> impl Iterator<Item = &'a CStr> {
        self.entries(ARGUMENT)
    }

    /// Everything as `name=value`.
    pub fn environment(self) -> impl Iterator<Item = &'a CStr> {
        self.entries(VARIABLE)
    }

    pub fn variable(self, name: &str) -> Option<&'a str> {
        let mut all = self.environment().filter_map(|text| text.to_str().ok());
        all.find_map(|text| text.strip_prefix(name)?.strip_prefix('='))
    }

    /// What a file is called, if this is the name of a capability for one.
    pub fn file_name(name: &str) -> Option<&str> {
        name.strip_prefix(FILE)
    }

    /// The handle of a file.
    pub fn file(self, name: &str) -> Option<u64> {
        let mut all = self.capabilities();
        all.find_map(|(other, handle)| (Self::file_name(other)? == name).then_some(handle))
    }

    /// The names of all capabilities, with their handles.
    pub fn capabilities(self) -> impl Iterator<Item = (&'a str, u64)> {
        self.entries(CAPABILITY).filter_map(|text| {
            let (handle, name) = text.to_bytes().split_first()?;
            Some((str::from_utf8(name).ok()?, u64::from(*handle) - 1))
        })
    }

    /// The handle for this name.
    pub fn capability(self, name: &str) -> Option<u64> {
        let mut all = self.capabilities();
        all.find_map(|(other, handle)| (other == name).then_some(handle))
    }
}
