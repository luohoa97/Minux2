//! Environment variables that can change.

use crate::Full;

const SIZE: usize = 2048;

/// Variables, in the order in which they were last set.
#[derive(Clone)]
pub struct Environment {
    /// Each as `name=value`, with a zero at the end.
    bytes: [u8; SIZE],
    length: usize,
}

impl Default for Environment {
    fn default() -> Self {
        Self::new()
    }
}

impl Environment {
    pub const fn new() -> Self {
        Self {
            bytes: [0; SIZE],
            length: 0,
        }
    }

    /// Letters, digits and underscores, without a digit at the start.
    pub fn is_name(name: &str) -> bool {
        let allowed = |c: u8| c.is_ascii_alphanumeric() || c == b'_';
        name.bytes().all(allowed) && name.bytes().next().is_some_and(|c| !c.is_ascii_digit())
    }

    /// Replaces the old value, if there is one. Without room, nothing changes.
    /// The name must be one, and the value can't have zeros.
    pub fn set(&mut self, name: &str, value: &str) -> Result<(), Full> {
        if !Self::is_name(name) || value.contains('\0') {
            return Err(Full);
        }
        let new = name.len() + value.len() + 2;
        let old = self.get(name).map_or(0, |old| name.len() + old.len() + 2);
        if self.length - old + new > SIZE {
            return Err(Full);
        }
        self.remove(name);
        for part in [name.as_bytes(), b"=", value.as_bytes(), b"\0"] {
            self.bytes[self.length..][..part.len()].copy_from_slice(part);
            self.length += part.len();
        }
        Ok(())
    }

    pub fn remove(&mut self, name: &str) {
        let mut start = 0;
        let found = self.iter().find_map(|(other, value)| {
            let length = other.len() + value.len() + 2;
            if other == name {
                return Some(length);
            }
            start += length;
            None
        });
        if let Some(length) = found {
            self.bytes.copy_within(start + length..self.length, start);
            self.length -= length;
        }
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.iter()
            .find_map(|(other, value)| (other == name).then_some(value))
    }

    /// Names with their values.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        let all = self.bytes[..self.length].split(|byte| *byte == 0);
        all.filter_map(|text| str::from_utf8(text).ok()?.split_once('='))
    }
}
