use crate::is_text;
use alloc::{format, string::String};

/// What a menu shows for an installed program. Only these lines come from its own entry:
/// others could start something else, or hide or replace another program.
const KEPT: &[&str] = &["Name", "GenericName", "Comment", "Categories", "Keywords"];
const MAX_VALUE: usize = 200;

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
        if has[place] || value.is_empty() || value.len() > MAX_VALUE || !is_text(value) {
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
