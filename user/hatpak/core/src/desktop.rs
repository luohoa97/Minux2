use crate::is_text;
use alloc::{
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};

/// What a menu shows for an installed program. Only these lines come from its own entry:
/// others could start something else, or hide or replace another program.
const KEPT: &[&str] = &[
    "Name",
    "GenericName",
    "Comment",
    "Categories",
    "Keywords",
    MIME_TYPE,
];
/// What it can open. People can choose it for that, but installing it doesn't.
const MIME_TYPE: &str = "MimeType";
const MAX_VALUE: usize = 200;
/// Programs for pictures or sound know many types.
const MAX_TYPES: usize = 4000;

/// Makes the entry from the program's own one, if there is any. `icon` is a path.
pub fn entry(name: &str, own: &str, icon: Option<&str>) -> String {
    let mut text = String::from("[Desktop Entry]\nType=Application\n");
    let lines = own
        .lines()
        .skip_while(|line| line.trim() != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['));
    let mut has = [false; KEPT.len()];
    for line in lines {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let Some(place) = KEPT.iter().position(|kept| *kept == key) else {
            continue;
        };
        let most = if key == MIME_TYPE {
            MAX_TYPES
        } else {
            MAX_VALUE
        };
        if has[place] || value.is_empty() || value.len() > most || !is_text(value) {
            continue;
        }
        has[place] = true;
        text += &format!("{key}={value}\n");
    }
    if !has[0] {
        text += &format!("Name={name}\n");
    }
    if let Some(icon) = icon {
        text += &format!("Icon={icon}\n");
    }
    // The launcher finds the program by its name, and only that.
    text + &format!("Exec={name}\nTerminal=false\n")
}

/// Which of these programs can open which type of file, from their names in the menu and what
/// [`entry`] made for them. Desktops look for that in a file `mimeinfo.cache` beside the
/// entries, as `update-desktop-database` makes it.
pub fn types<'a>(entries: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let mut programs = BTreeMap::<&str, Vec<&str>>::new();
    for (name, entry) in entries {
        let types = entry
            .lines()
            .find_map(|line| line.strip_prefix(MIME_TYPE)?.strip_prefix('='));
        for kind in types.unwrap_or_default().split(';').map(str::trim) {
            // Anything else could be another line of that file.
            let is_fine = |c: char| c.is_ascii_alphanumeric() || "/+-._".contains(c);
            if kind.is_empty() || !kind.chars().all(is_fine) {
                continue;
            }
            let names = programs.entry(kind).or_default();
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    let mut text = "[MIME Cache]\n".to_string();
    for (kind, mut names) in programs {
        names.sort_unstable();
        text += &format!("{kind}={};\n", names.join(";"));
    }
    text
}
