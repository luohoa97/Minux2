//! Which signals a program wants. That only makes it hear less: what it may hear is decided
//! elsewhere.

use crate::wire::{Kind, Message};
use alloc::{string::String, vec::Vec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Sender,
    Interface,
    Member,
    Path,
    /// This path, and all below it.
    PathNamespace,
    Destination,
    Argument(usize),
    /// For paths, where one is the start of the other.
    ArgumentPath(usize),
    /// The first argument is this name or starts with it.
    FirstNamespace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rule {
    /// Whether signals can fit at all.
    signals: bool,
    parts: Vec<(Part, String)>,
}

/// Whether a path or name is this one or below it.
fn is_below(text: &str, start: &str, separator: char) -> bool {
    text.strip_prefix(start)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(separator) || start == "/")
}

impl Rule {
    /// Reads something like `type='signal',member='Changed'`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut rule = Self {
            signals: true,
            parts: Vec::new(),
        };
        let mut rest = text.trim_start();
        while !rest.is_empty() {
            let (key, after) = rest.split_once('=')?;
            let mut value = String::new();
            let mut is_quoted = false;
            let mut end = after.len();
            let mut characters = after.char_indices().peekable();
            while let Some((at, c)) = characters.next() {
                match c {
                    '\'' => is_quoted = !is_quoted,
                    ',' if !is_quoted => {
                        end = at;
                        break;
                    }
                    '\\' if !is_quoted && characters.peek().is_some_and(|(_, c)| *c == '\'') => {
                        characters.next();
                        value.push('\'');
                    }
                    _ => value.push(c),
                }
            }
            if is_quoted {
                return None;
            }
            rest = after[end..].trim_start_matches(',').trim_start();
            rule.add(key.trim(), value)?;
        }
        Some(rule)
    }

    fn add(&mut self, key: &str, value: String) -> Option<()> {
        let part = match key {
            "type" => {
                let kinds = ["signal", "method_call", "method_return", "error"];
                self.signals = value == "signal";
                return kinds.contains(&&*value).then_some(());
            }
            // Nobody hears what isn't for them, so there is nothing to choose.
            "eavesdrop" => return matches!(&*value, "true" | "false").then_some(()),
            "sender" => Part::Sender,
            "interface" => Part::Interface,
            "member" => Part::Member,
            "path" => Part::Path,
            "path_namespace" => Part::PathNamespace,
            "destination" => Part::Destination,
            "arg0namespace" => Part::FirstNamespace,
            _ => {
                let number = key.strip_prefix("arg")?;
                let path = number.strip_suffix("path");
                let number = path.unwrap_or(number).parse().ok().filter(|n| *n < 64)?;
                match path {
                    Some(_) => Part::ArgumentPath(number),
                    None => Part::Argument(number),
                }
            }
        };
        self.parts.push((part, value));
        Some(())
    }

    /// `is_from` says whether the sender has a name.
    pub fn fits(&self, message: &Message, is_from: impl Fn(&str) -> bool) -> bool {
        let is = |field: &Option<String>, value: &str| field.as_deref() == Some(value);
        let fits = |(part, value): &(Part, String)| match *part {
            Part::Sender => is_from(value),
            Part::Interface => is(&message.interface, value),
            Part::Member => is(&message.member, value),
            Part::Path => is(&message.path, value),
            Part::PathNamespace => {
                let path = message.path.as_deref();
                path.is_some_and(|path| is_below(path, value, '/'))
            }
            Part::Destination => is(&message.destination, value),
            Part::Argument(number) => message.text(number) == Some((value, false)),
            Part::ArgumentPath(number) => message.text(number).is_some_and(|(text, _)| {
                text == value
                    || value.ends_with('/') && text.starts_with(&**value)
                    || text.ends_with('/') && value.starts_with(text)
            }),
            Part::FirstNamespace => {
                let first = message.text(0);
                first.is_some_and(|(text, is_path)| !is_path && is_below(text, value, '.'))
            }
        };
        self.signals && message.kind == Kind::Signal && self.parts.iter().all(fits)
    }
}
