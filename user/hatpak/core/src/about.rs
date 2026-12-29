use alloc::{format, string::String};

/// The longest name of a program. The launcher takes no longer ones.
pub const MAX_NAME: usize = 32;
/// The longest version, summary and address.
const MAX_VERSION: usize = 32;
const MAX_SUMMARY: usize = 100;
const MAX_URL: usize = 200;

/// The file `about`, which whoever makes a program writes:
///
/// ```text
/// name cube
/// version 1.2
/// repository https://example.com/programs
/// summary A cube that spins
/// ```
///
/// Without a repository, there are no updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct About<'a> {
    pub name: &'a str,
    pub version: &'a str,
    /// Without a slash at the end.
    pub repository: Option<&'a str>,
    pub summary: &'a str,
}

impl<'a> About<'a> {
    /// Fails with what is wrong.
    pub fn parse(text: &'a str) -> Result<Self, &'static str> {
        let (mut name, mut version, mut repository, mut summary) = (None, None, None, None);
        for line in text.lines().filter(|line| !line.trim().is_empty()) {
            let (word, value) = line.split_once(' ').unwrap_or((line, ""));
            let place = match word {
                "name" => &mut name,
                "version" => &mut version,
                "repository" => &mut repository,
                "summary" => &mut summary,
                _ => return Err("it has a line that isn't a name, version, repository or summary"),
            };
            if place.replace(value.trim()).is_some() {
                return Err("it says something twice");
            }
        }
        let name = name.filter(|name| is_name(name)).ok_or(
            "a name has 1 to 32 characters, which are small letters, digits, dots and dashes",
        )?;
        let version = version
            .filter(|version| is_version(version))
            .ok_or("a version has 1 to 32 characters and no spaces")?;
        let repository = match repository {
            None => None,
            Some(url) => {
                Some(repository_url(url).ok_or("a repository's address starts with https://")?)
            }
        };
        let summary = summary.unwrap_or("");
        if summary.len() > MAX_SUMMARY || !is_text(summary) {
            return Err("a summary has at most 100 bytes in one line");
        }
        Ok(Self {
            name,
            version,
            repository,
            summary,
        })
    }

    /// What the signature says that it's for.
    pub fn title(&self) -> String {
        format!("{} {}", self.name, self.version)
    }
}

/// Whether a program can have this name. It's part of paths, commands and lines, so it has
/// nothing special in it. Two names never differ only in capital letters.
pub fn is_name(name: &str) -> bool {
    let is_plain = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    name.len() <= MAX_NAME
        && name.bytes().next().is_some_and(is_plain)
        && name.bytes().all(|c| is_plain(c) || b"-.".contains(&c))
        // A program's needs are beside others.
        && !name.ends_with(".needs")
}

pub(crate) fn is_version(version: &str) -> bool {
    let is_fine = |c: char| c.is_ascii_alphanumeric() || ".-+_~".contains(c);
    (1..=MAX_VERSION).contains(&version.len()) && version.chars().all(is_fine)
}

/// Whether a terminal or a menu can show this without a surprise.
pub fn is_text(text: &str) -> bool {
    // Some characters change the direction of what comes after them, or show nothing.
    let is_odd = |c: char| {
        c.is_control()
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}')
            || matches!(c, '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    !text.chars().any(is_odd)
}

/// The address of a repository, always written the same way. Only encrypted ones count.
pub fn repository_url(url: &str) -> Option<&str> {
    let url = url.trim_end_matches('/');
    let rest = url.strip_prefix("https://")?;
    // No name and password, which could look like the host, and nothing after the path.
    let is_fine = |c: char| c.is_ascii_alphanumeric() || "-._~/:%+".contains(c);
    let host = rest.split('/').next().unwrap_or("");
    let fits = url.len() <= MAX_URL && !host.is_empty() && rest.chars().all(is_fine);
    fits.then_some(url)
}
