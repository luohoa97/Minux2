//! When something has to be built again. A key has a line for everything that a build
//! depends on, so it can also say why.

use sha2::{Digest, Sha256};
use std::fmt::Write;

/// Change this when the builder does something in another way, so that everything gets built
/// again.
const BUILDER: &str = "3";

/// What the C library is called in a key.
const LIBRARY: &str = "the C library";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Key(Vec<(String, String)>);

#[derive(Debug, PartialEq)]
pub enum Work {
    Nothing,
    /// Only the C library changed, and not its headers. So what is compiled stays.
    Link,
    /// Everything, and why.
    All(String),
}

impl Key {
    pub fn new() -> Self {
        let mut key = Self::default();
        key.add("the builder", BUILDER);
        key
    }

    pub fn add(&mut self, what: &str, contents: impl AsRef<[u8]>) {
        self.0.push((what.to_owned(), hash(contents)));
    }

    /// For what has the C library inside, which other libraries don't.
    pub fn add_library(&mut self, contents: &[u8]) {
        self.add(LIBRARY, contents);
    }

    pub fn to_text(&self) -> String {
        let mut text = String::new();
        for (what, hash) in &self.0 {
            // Writing to a string can't fail.
            let _ = writeln!(text, "{hash} {what}");
        }
        text
    }

    /// Reads what [`Self::to_text`] wrote.
    pub fn parse(text: &str) -> Self {
        let lines = text.lines().filter_map(|line| line.split_once(' '));
        Self(
            lines
                .map(|(hash, what)| (what.to_owned(), hash.to_owned()))
                .collect(),
        )
    }

    /// What to do if the last build had the key `old`.
    pub fn work_after(&self, old: Option<&Self>) -> Work {
        let Some(old) = old else {
            return Work::All("it's new".to_owned());
        };
        let differs = |this: &Self, other: &Self| -> Vec<String> {
            let changed = this.0.iter().filter(|line| !other.0.contains(line));
            changed.map(|(what, _)| what.clone()).collect()
        };
        let mut changed = differs(self, old);
        for what in differs(old, self) {
            if !changed.contains(&what) {
                changed.push(what);
            }
        }
        match &changed[..] {
            [] => Work::Nothing,
            [what] if what == LIBRARY => Work::Link,
            all => Work::All(format!("{} changed", all.join(" and "))),
        }
    }
}

pub fn hash(contents: impl AsRef<[u8]>) -> String {
    let digest = Sha256::digest(contents);
    digest.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(recipe: &str, headers: &str, library: &str) -> Key {
        let mut key = Key::new();
        key.add("its recipe", recipe);
        key.add("Minux's headers", headers);
        key.add_library(library.as_bytes());
        key
    }

    #[test]
    fn does_only_what_is_necessary() {
        let old = key("a", "b", "c");
        let work = |new: Key| new.work_after(Some(&old));
        assert_eq!(work(key("a", "b", "c")), Work::Nothing);
        assert_eq!(work(key("a", "b", "x")), Work::Link);
        assert_eq!(
            work(key("x", "b", "c")),
            Work::All("its recipe changed".into())
        );
        assert!(matches!(work(key("a", "x", "x")), Work::All(_)));
        assert!(matches!(old.work_after(None), Work::All(_)));
        let mut more = old.clone();
        more.add("ncurses", "d");
        assert_eq!(
            old.work_after(Some(&more)),
            Work::All("ncurses changed".into())
        );
        assert_eq!(Key::parse(&old.to_text()), old);
    }
}
