//! The program that wants something.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use start_page::Needs;

/// How many characters a hash has.
const ID: usize = 64;
/// How long the name of a program can be here.
const MAX_NAME: usize = 32;
/// How much of its path people see.
const MAX_PATH: usize = 56;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// Stands for exactly this program.
    pub id: String,
    pub name: String,
    pub path: String,
}

impl Program {
    /// Takes a line for each from the start of a text, and returns the rest too.
    pub(crate) fn take(text: &str) -> Option<(Self, &str)> {
        let mut lines = text.splitn(4, '\n');
        let id = lines.next()?.strip_prefix("id ")?;
        let name = lines.next()?.strip_prefix("name ")?;
        let path = lines.next()?.strip_prefix("path ")?;
        let rest = lines.next()?;
        let is_hash = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        if id.len() != ID || !id.bytes().all(is_hash) {
            return None;
        }
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        if name.is_empty() || name.len() > MAX_NAME || !name.chars().all(is_plain) {
            return None;
        }
        let program = Self {
            id: id.into(),
            name: name.into(),
            path: shorten(path),
        };
        Some((program, rest))
    }

    /// The lines that [`Self::take`] reads.
    pub(crate) fn text(&self) -> String {
        let Self { id, name, path } = self;
        format!("id {id}\nname {name}\npath {path}\n")
    }
}

/// Reads what a shell sent: a program, and a line for each [`Want`](start_page::Want) that it
/// may ask for. The shell can be trusted, but what it says comes from a file that someone
/// downloaded, so nothing here may look like something else.
pub fn parse(text: &str) -> Option<(Program, Vec<String>)> {
    let (program, rest) = Program::take(text)?;
    let lines: Vec<&str> = rest.lines().collect();
    if lines.is_empty() || !lines.iter().all(|line| is_want(line)) {
        return None;
    }
    Some((program, lines.into_iter().map(String::from).collect()))
}

/// Whether a line is exactly one thing that a downloaded program can want.
pub(crate) fn is_want(line: &str) -> bool {
    let Ok(needs) = Needs::parse(line) else {
        return false;
    };
    let needs = needs.for_download();
    let mut wants = needs.wants();
    wants.next().is_some_and(|want| want.to_string() == line) && wants.next().is_none()
}

/// Keeps the end of a path, which says the most, and only characters that look like
/// themselves.
fn shorten(path: &str) -> String {
    let is_plain = |c: char| c.is_ascii_graphic() || c.is_alphanumeric() || " …".contains(c);
    let all: Vec<char> = path
        .chars()
        .map(|c| if is_plain(c) { c } else { '?' })
        .collect();
    match all.len().checked_sub(MAX_PATH) {
        None | Some(0) => all.into_iter().collect(),
        Some(over) => ['…'].iter().chain(&all[over + 1..]).collect(),
    }
}
