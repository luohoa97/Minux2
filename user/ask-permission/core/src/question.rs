//! What someone wants to know from the user.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use start_page::{Needs, Network, Want};

/// How many characters a hash has.
const ID: usize = 64;
/// How long the name of a program can be here.
const MAX_NAME: usize = 32;
/// How much of its path people see.
const MAX_PATH: usize = 56;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    /// Stands for exactly this program and what it wants.
    pub id: String,
    pub name: String,
    pub path: String,
    /// A line for each [`Want`].
    wants: Vec<String>,
}

impl Question {
    /// Reads what a shell sent. The shell can be trusted, but what it says comes from a file
    /// that someone downloaded, so nothing here may look like something else.
    pub fn parse(text: &str) -> Option<Self> {
        let mut lines = text.splitn(4, '\n');
        let id = lines.next()?.strip_prefix("id ")?;
        let name = lines.next()?.strip_prefix("name ")?;
        let path = lines.next()?.strip_prefix("path ")?;
        let needs = lines.next()?;
        let is_hash = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        if id.len() != ID || !id.bytes().all(is_hash) {
            return None;
        }
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
        if name.is_empty() || name.len() > MAX_NAME || !name.chars().all(is_plain) {
            return None;
        }
        let needs = Needs::parse(needs).ok()?.for_download();
        let wants: Vec<_> = needs.wants().map(|want| want.to_string()).collect();
        (!wants.is_empty()).then(|| Self {
            id: id.into(),
            name: name.into(),
            path: shorten(path),
            wants,
        })
    }

    /// What the window asks.
    pub fn title(&self) -> String {
        format!("Allow {} to do this?", self.name)
    }

    /// Where the program is, because its name can be anything.
    pub fn origin(&self) -> String {
        format!("A downloaded program: {}", self.path)
    }

    /// A sentence for each thing that it wants.
    pub fn lines(&self) -> Vec<String> {
        self.with_wants(|wants| wants.iter().copied().map(sentence).collect())
    }

    /// What someone should know who agrees to all of it.
    pub fn warning(&self) -> &'static str {
        let sends = self.with_wants(|all| all.iter().any(|want| matches!(want, Want::Network(_))));
        let reads =
            self.with_wants(|all| all.iter().any(|want| matches!(want, Want::Directory(_))));
        if sends && reads {
            "With both, it can send those files to anyone."
        } else {
            ""
        }
    }

    /// The wants in a few words, for a list.
    pub fn summary(&self) -> String {
        let short = |want: &Want| match want {
            Want::Network(Network::Internet) => String::from("the internet"),
            Want::Network(_) => "hosts in its arguments".into(),
            Want::Directory(path) => format!("~/{path}"),
        };
        self.with_wants(|wants| wants.iter().map(short).collect::<Vec<_>>().join(", "))
    }

    /// The same text that [`Self::parse`] reads.
    pub fn text(&self) -> String {
        let Self { id, name, path, .. } = self;
        format!(
            "id {id}\nname {name}\npath {path}\n{}\n",
            self.wants.join("\n")
        )
    }

    fn with_wants<R>(&self, f: impl FnOnce(&[Want]) -> R) -> R {
        let text = self.wants.join("\n");
        let needs = Needs::parse(&text).expect("it was parsed before");
        f(&needs.wants().collect::<Vec<_>>())
    }
}

fn sentence(want: Want) -> String {
    match want {
        Want::Network(Network::Internet) => "Use the internet".into(),
        Want::Network(_) => "Use the internet, but only the hosts you type after its name".into(),
        Want::Directory(path) => format!("See, change and delete everything in ~/{path}"),
    }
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
