use crate::{
    about::{is_name, is_text, is_version},
    from_hex, to_hex,
};
use alloc::{format, string::String, vec::Vec};

/// What a repository has. It's a text with a line for each program:
///
/// ```text
/// cube 1798560000 48213 5b41… cube.hatpak 1.2 A cube that spins
/// ```
///
/// That's the name, the number of the version, how long the file is, its SHA-256 hash, its
/// name, the version and the summary. A file that is somewhere else has its whole address
/// instead of a name, which starts with `https://`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct List<'a> {
    pub items: Vec<Item<'a>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Item<'a> {
    pub name: &'a str,
    /// Newer versions have higher ones.
    pub number: u64,
    pub size: u64,
    pub hash: [u8; 32],
    /// In the directory of the list, or an address.
    pub file: &'a str,
    pub version: &'a str,
    pub summary: &'a str,
}

impl<'a> List<'a> {
    /// All of it has to make sense.
    pub fn parse(text: &'a str) -> Option<Self> {
        let items: Vec<_> = text.lines().map(Item::parse).collect::<Option<_>>()?;
        let is_first =
            |(i, item): (usize, &Item)| items[..i].iter().all(|other| other.name != item.name);
        let has_each_once = items.iter().enumerate().all(is_first);
        has_each_once.then_some(Self { items })
    }

    pub fn find(&self, name: &str) -> Option<&Item<'a>> {
        self.items.iter().find(|item| item.name == name)
    }

    pub fn text(&self) -> String {
        self.items.iter().map(Item::line).collect()
    }
}

impl<'a> Item<'a> {
    fn parse(line: &'a str) -> Option<Self> {
        let mut words = line.splitn(7, ' ');
        let mut next = || words.next();
        let item = Self {
            name: next()?,
            number: next()?.parse().ok()?,
            size: next()?.parse().ok()?,
            hash: from_hex(next()?)?,
            file: next()?,
            version: next()?,
            summary: next()?,
        };
        let fits = is_name(item.name)
            && is_file(item.file)
            && is_version(item.version)
            && is_text(item.summary);
        fits.then_some(item)
    }

    /// Where to get it, if the list is from this repository.
    pub fn url(&self, repository: &str) -> String {
        match self.is_elsewhere() {
            true => self.file.into(),
            false => format!("{repository}/{}", self.file),
        }
    }

    pub fn is_elsewhere(&self) -> bool {
        self.file.starts_with(SAFE)
    }

    fn line(&self) -> String {
        let Self {
            name,
            number,
            size,
            file,
            version,
            summary,
            ..
        } = self;
        let hash = to_hex(&self.hash);
        format!("{name} {number} {size} {hash} {file} {version} {summary}\n")
    }
}

const SAFE: &str = "https://";

/// Whether this can be a file beside the list, or the address of one.
fn is_file(file: &str) -> bool {
    match file.strip_prefix(SAFE) {
        Some(address) => {
            let mut parts = address.split('/');
            let is_part = |part: &str| {
                let is_fine = |c: char| c.is_ascii_alphanumeric() || "-._+~%".contains(c);
                !part.is_empty() && !part.starts_with('.') && part.chars().all(is_fine)
            };
            let has_host = parts.next().is_some_and(is_part);
            has_host && parts.next_back().is_some_and(is_name_of_file) && parts.all(is_part)
        }
        None => is_name_of_file(file),
    }
}

fn is_name_of_file(name: &str) -> bool {
    let is_fine = |c: char| c.is_ascii_alphanumeric() || "-._+~".contains(c);
    name.ends_with(".hatpak") && !name.starts_with('.') && name.chars().all(is_fine)
}
