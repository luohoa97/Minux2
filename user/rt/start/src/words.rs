//! Splits what someone typed into words.

use crate::Environment;

/// Why a line makes no sense.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unclear {
    /// A quote has no end.
    Quote,
    /// There isn't enough room.
    TooLong,
}

/// The words of a line. Some may be empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Words<'a>(&'a str);

impl<'a> Words<'a> {
    /// Spaces separate words, except in quotes and after a backslash. `$NAME` stands
    /// for the variable's value, and `~` at the start of a word for that of `HOME`.
    /// Between single quotes, everything stands for itself.
    ///
    /// A value never becomes more than one word, whatever is in it. A word that is
    /// only an empty value doesn't count, unless it's in quotes.
    pub fn split(
        text: &str,
        environment: &Environment,
        room: &'a mut [u8],
    ) -> Result<Self, Unclear> {
        let mut length = 0;
        let mut add = |text: &str| {
            let place = room.get_mut(length..length + text.len());
            let place = place.ok_or(Unclear::TooLong)?;
            place.copy_from_slice(text.as_bytes());
            length += text.len();
            Ok(())
        };
        let mut rest = text;
        loop {
            rest = rest.trim_start_matches(is_space);
            if rest.is_empty() {
                break;
            }
            let mut counts = false;
            if let Some(after) = rest.strip_prefix('~')
                && (after.is_empty() || after.starts_with('/') || after.starts_with(is_space))
                && let Some(home) = environment.get("HOME")
            {
                add(home)?;
                rest = after;
                counts = true;
            }
            let mut quoted = false;
            while let Some(c) = rest.chars().next()
                && (quoted || !is_space(c))
            {
                let (this, after) = rest.split_at(c.len_utf8());
                rest = after;
                counts |= c != '$';
                match c {
                    '"' => quoted = !quoted,
                    '\'' if !quoted => {
                        let (inside, after) = after.split_once('\'').ok_or(Unclear::Quote)?;
                        add(inside)?;
                        rest = after;
                    }
                    '\\' => {
                        let next = after.chars().next();
                        let next = next.filter(|c| !quoted || matches!(c, '"' | '\\' | '$'));
                        let length = next.map_or(0, char::len_utf8);
                        add(if length > 0 { &after[..length] } else { this })?;
                        rest = &after[length..];
                    }
                    '$' => {
                        let is_end = |c: char| !c.is_ascii_alphanumeric() && c != '_';
                        let end = after.find(is_end).unwrap_or(after.len());
                        let (name, after) = after.split_at(end);
                        let value = if Environment::is_name(name) {
                            rest = after;
                            environment.get(name).unwrap_or("")
                        } else {
                            this
                        };
                        add(value)?;
                        counts |= !value.is_empty();
                    }
                    // This one separates the words below.
                    '\0' => {}
                    _ => add(this)?,
                }
            }
            if quoted {
                return Err(Unclear::Quote);
            }
            if counts {
                add("\0")?;
            }
        }
        let words = str::from_utf8(&room[..length]);
        Ok(Self(words.expect("it's made of text")))
    }

    pub fn iter(self) -> impl Iterator<Item = &'a str> {
        self.0.split_terminator('\0')
    }
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t')
}
