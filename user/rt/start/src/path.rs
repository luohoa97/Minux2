//! Absolute paths.

use crate::Full;

const MAX: usize = 256;

/// Starts with a slash. Has no double slashes, `.` or `..`, and no slash at the end,
/// except if it's the top.
#[derive(Clone, Copy)]
pub struct Path {
    bytes: [u8; MAX],
    length: usize,
}

impl Path {
    pub const TOP: Self = {
        let mut bytes = [0; MAX];
        bytes[0] = b'/';
        Self { bytes, length: 1 }
    };

    pub fn as_str(&self) -> &str {
        str::from_utf8(&self.bytes[..self.length]).expect("it's made of text")
    }

    /// Where a path leads from here. There are no links, so `..` always goes back what
    /// comes before it.
    pub fn join(&self, path: &str) -> Result<Self, Full> {
        let mut new = if path.starts_with('/') {
            Self::TOP
        } else {
            *self
        };
        for part in path.split('/') {
            match part {
                "" | "." => {}
                ".." => new.length = new.as_str().rfind('/').unwrap_or(0).max(1),
                part => {
                    if new.length > 1 {
                        new.push("/")?;
                    }
                    new.push(part)?;
                }
            }
        }
        Ok(new)
    }

    fn push(&mut self, text: &str) -> Result<(), Full> {
        let place = self.bytes.get_mut(self.length..self.length + text.len());
        place.ok_or(Full)?.copy_from_slice(text.as_bytes());
        self.length += text.len();
        Ok(())
    }

    /// If this is a directory or inside of it, the rest of the path from there.
    pub fn inside(&self, directory: &str) -> Option<&str> {
        let rest = self
            .as_str()
            .strip_prefix(directory.trim_end_matches('/'))?;
        if rest.is_empty() {
            return Some(rest);
        }
        rest.strip_prefix('/')
    }
}
