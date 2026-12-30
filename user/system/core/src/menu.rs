//! The bootloader's menu. See [its documentation](https://codeberg.org/Limine/Limine/src/branch/trunk/CONFIG.md).

use crate::{Hex, KEPT, RUNNING, VERSIONS};
use core::fmt::{self, Write};

/// How long the menu shows before the newest version starts. Enter starts it at once, and
/// other keys stop the countdown.
const SECONDS: u32 = 3;

/// What comes before the entries. There only is something to see if there's a choice. `more`
/// has other settings, as lines.
pub fn write_settings(to: &mut impl Write, count: usize, more: &str) -> fmt::Result {
    match count {
        0 | 1 => writeln!(to, "timeout: 0\nquiet: yes")?,
        // Without a list of files after it. A mouse would stop the countdown.
        _ => writeln!(to, "timeout: {SECONDS}\nterse: yes\nmouse: no")?,
    }
    write!(to, "interface_branding: Minux\n{more}")
}

/// The settings that [`write_settings`] doesn't make itself.
fn other_settings(settings: &str) -> impl Iterator<Item = &str> {
    const OWN: [&str; 5] = ["timeout", "quiet", "terse", "mouse", "interface_branding"];
    let lines = settings.lines().filter(|line| !line.trim().is_empty());
    lines.filter(|line| {
        let name = line.split(':').next().unwrap_or_default();
        !OWN.contains(&name.trim())
    })
}

/// Writes an entry. The first file is the kernel. If they come with hashes, the bootloader
/// checks them.
pub fn write_entry<'a>(
    to: &mut impl Write,
    title: &str,
    directory: impl fmt::Display,
    options: &str,
    files: impl Iterator<Item = (&'a str, Option<&'a [u8]>)>,
) -> fmt::Result {
    writeln!(to, "/{title}\n    protocol: limine")?;
    for (i, (name, hash)) in files.enumerate() {
        let kind = if i == 0 { "path" } else { "module_path" };
        write!(to, "    {kind}: boot():/{directory}/{name}")?;
        if let Some(hash) = hash {
            write!(to, "#{}", Hex(hash))?;
        }
        to.write_str("\n")?;
        match i {
            0 if options.is_empty() => {}
            0 => writeln!(to, "    cmdline: {options}")?,
            _ => writeln!(to, "    module_string: {name}")?,
        }
    }
    Ok(())
}

/// Whether something can be the title of an entry. Other letters mean something in the menu.
pub fn is_title(title: &str) -> bool {
    let fits = |c: char| c.is_alphanumeric() || " .-_+():".contains(c);
    !title.trim().is_empty() && title.len() <= 128 && title.chars().all(fits)
}

/// One version in a menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    /// Without the slash at the start and empty lines at the end.
    text: &'a str,
}

impl<'a> Entry<'a> {
    pub fn title(&self) -> &'a str {
        self.text.lines().next().unwrap_or_default()
    }

    /// The ID, from where the kernel is.
    pub fn id(&self) -> &'a str {
        let mut lines = self.text.lines().map(str::trim);
        let path = lines.find_map(|line| line.strip_prefix("path: boot():/"));
        let path = path.and_then(|path| path.strip_prefix(VERSIONS)?.strip_prefix('/'));
        let id = path.and_then(|path| Some(path.split_once('/')?.0));
        id.unwrap_or_default()
    }

    /// Whether the system finds out that it's this one when it runs.
    pub fn is_known(&self) -> bool {
        let mut names = self.text.lines().map(str::trim);
        names.any(|line| line.strip_prefix("module_string: ") == Some(RUNNING))
    }
}

/// How many entries a menu has at most.
pub const MAX: usize = 8;

/// A menu in the order in which it shows its entries. The first one starts by itself.
#[derive(Clone, Copy)]
pub struct Menu<'a> {
    settings: &'a str,
    entries: [Option<Entry<'a>>; MAX],
}

impl<'a> Menu<'a> {
    pub fn parse(text: &'a str) -> Self {
        let mut parts = text.split("\n/");
        let settings = parts.next().unwrap_or_default();
        let mut parts = parts.map(|part| Entry {
            text: part.trim_end(),
        });
        Self {
            settings,
            entries: core::array::from_fn(|_| parts.next()),
        }
    }

    /// Reads a single entry.
    pub fn entry(text: &'a str) -> Entry<'a> {
        Entry {
            text: text.trim_start_matches('/').trim_end(),
        }
    }

    pub fn entries(&self) -> impl Iterator<Item = Entry<'a>> + Clone {
        self.entries.into_iter().flatten()
    }

    pub fn find(&self, id: &str) -> Option<Entry<'a>> {
        self.entries().find(|entry| entry.id() == id)
    }

    /// Puts a version first, which may be there already. The oldest ones leave the menu, but
    /// never the one that runs now: that's the only one that surely works.
    pub fn put_first(&mut self, new: Entry<'a>, running: &str) {
        let old = self.entries;
        let mut others = old.into_iter().flatten();
        let mut others = others.by_ref().filter(|entry| entry.id() != new.id());
        self.entries = core::array::from_fn(|i| match i {
            0 => Some(new),
            _ => others.next(),
        });
        self.keep(KEPT, running);
    }

    /// Takes out the oldest ones, until there are so many.
    fn keep(&mut self, count: usize, running: &str) {
        while self.entries().count() > count.max(1) && self.drop_oldest(running) {}
    }

    /// Takes out the oldest one that neither runs nor comes next. Returns whether there was
    /// one.
    pub fn drop_oldest(&mut self, running: &str) -> bool {
        let entries = self.entries.iter_mut().skip(1).rev();
        let mut old = entries.filter(|entry| entry.is_some_and(|entry| entry.id() != running));
        let Some(oldest) = old.next() else {
            return false;
        };
        *oldest = None;
        let mut rest = self.entries.into_iter().flatten();
        self.entries = core::array::from_fn(|_| rest.next());
        true
    }

    /// The one to go back to. If another one than the running one comes next, that's the one
    /// that runs. Otherwise it's the one from before.
    pub fn previous(&self, running: &str) -> Option<Entry<'a>> {
        let next = self.entries().next()?;
        match next.id() == running {
            true => self.entries().nth(1),
            false => self.find(running),
        }
    }
}

impl fmt::Display for Menu<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write_settings(f, self.entries().count(), "")?;
        for line in other_settings(self.settings) {
            writeln!(f, "{line}")?;
        }
        for entry in self.entries() {
            writeln!(f, "\n/{}", entry.text)?;
        }
        Ok(())
    }
}
