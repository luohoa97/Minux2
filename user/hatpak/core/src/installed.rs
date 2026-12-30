use crate::{
    about::{is_name, is_text, is_version, repository_url},
    from_hex, to_hex, value,
};
use alloc::{format, string::String, vec::Vec};

/// Where a program's file of needs is in its contents, in between `/` and `NAME.needs`.
pub const NEEDS: &str = "share/needs";

/// An installed program: a small file with its name, so that an update can replace all of it at
/// once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Installed<'a> {
    pub name: &'a str,
    /// Only later versions replace it.
    pub number: u64,
    pub version: &'a str,
    /// Who made it. Together with the name, this says which program it is.
    pub key: [u8; 32],
    /// Where updates come from.
    pub repository: Option<&'a str>,
}

const START: &str = "hatpak 1";

impl<'a> Installed<'a> {
    /// Reads the file with this name.
    pub fn parse(name: &str, text: &'a str) -> Option<Self> {
        // Without its end, it wasn't written completely.
        let text = text.strip_suffix("\nend\n")?;
        let mut lines = text.lines();
        if lines.next()? != START {
            return None;
        }
        let installed = Self {
            name: value(&mut lines, "name")?,
            number: value(&mut lines, "number")?.parse().ok()?,
            version: value(&mut lines, "version")?,
            key: from_hex(value(&mut lines, "key")?)?,
            repository: match lines.next() {
                None => None,
                Some(line) => Some(line.strip_prefix("repository ").and_then(repository_url)?),
            },
        };
        let fits = installed.name == name
            && is_name(name)
            && is_version(installed.version)
            && lines.next().is_none();
        fits.then_some(installed)
    }

    pub fn text(&self) -> String {
        let Self {
            name,
            number,
            version,
            ..
        } = self;
        let key = to_hex(&self.key);
        let repository = self.repository.map(|url| format!("repository {url}\n"));
        let repository = repository.unwrap_or_default();
        format!(
            "{START}\nname {name}\nnumber {number}\nversion {version}\nkey {key}\n{repository}end\n"
        )
    }

    /// The name of the directory with its contents.
    pub fn files(&self) -> String {
        format!("{}-{}", self.name, self.number)
    }
}

/// A repository that the user added, or that a program came with. Its file is called like the
/// hash of its address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Remote<'a> {
    /// What the user calls it. Without a name, that's its address.
    pub name: &'a str,
    pub url: &'a str,
    /// Remembered from the first time.
    pub key: [u8; 32],
    /// The number of the newest list so far. Nobody can go back to an older one.
    pub number: u64,
    pub title: &'a str,
}

impl<'a> Remote<'a> {
    pub fn parse(text: &'a str) -> Option<Self> {
        let mut lines = text.strip_suffix("\nend\n")?.lines();
        let mut remote = Self {
            name: "",
            url: value(&mut lines, "url")?,
            key: from_hex(value(&mut lines, "key")?)?,
            number: value(&mut lines, "number")?.parse().ok()?,
            title: value(&mut lines, "title")?,
        };
        remote.name = match lines.next() {
            None => remote.url,
            Some(line) => line.strip_prefix("name ").filter(|name| is_name(name))?,
        };
        let fits = repository_url(remote.url) == Some(remote.url)
            && is_text(remote.title)
            && lines.next().is_none();
        fits.then_some(remote)
    }

    pub fn text(&self) -> String {
        let Self {
            name,
            url,
            number,
            title,
            ..
        } = self;
        let key = to_hex(&self.key);
        let name = match name == url {
            true => String::new(),
            false => format!("name {name}\n"),
        };
        format!("url {url}\nkey {key}\nnumber {number}\ntitle {title}\n{name}end\n")
    }

    /// Whether the user means this one, by its name or its address.
    pub fn is_called(&self, word: &str) -> bool {
        self.name == word || repository_url(word) == Some(self.url)
    }
}

/// A name for a repository that nobody gave one: the end of its address, or else its host.
pub fn name_for(url: &str, is_taken: impl Fn(&str) -> bool) -> String {
    let rest = url.strip_prefix("https://").unwrap_or(url);
    let mut parts = [rest.rsplit('/').next(), rest.split('/').next()].into_iter();
    let name = parts.find_map(|part| part.map(str::to_lowercase).filter(|part| is_name(part)));
    let Some(name) = name else {
        return url.into();
    };
    let others = (2..100).map(|i| format!("{name}-{i}"));
    let mut all = core::iter::once(name.clone()).chain(others);
    let free = all.find(|name| is_name(name) && !is_taken(name));
    free.unwrap_or_else(|| url.into())
}

/// The repositories that come with the system. Each line of the text has a name, an address and
/// a key. What makes no sense is left out, and so are lines that start with `#`.
pub fn defaults(text: &str) -> Vec<Remote<'_>> {
    let read = |line| {
        let mut words = str::split_ascii_whitespace(line);
        let name = words.next().filter(|name| is_name(name))?;
        let url = words.next().and_then(repository_url)?;
        let key = from_hex(words.next()?)?;
        words.next().is_none().then_some(Remote {
            name,
            url,
            key,
            number: 0,
            title: url,
        })
    };
    text.lines().filter_map(read).collect()
}

/// The programs that come by themselves. Each line of the text has the name of a repository that
/// came with the system, and of a program from there. The rest is as in [`defaults`].
pub fn first(text: &str) -> Vec<(&str, &str)> {
    let read = |line| {
        let mut words = str::split_ascii_whitespace(line);
        let both = (words.next()?, words.next()?);
        let fits = words.next().is_none() && is_name(both.0) && is_name(both.1);
        fits.then_some(both)
    };
    text.lines().filter_map(read).collect()
}
