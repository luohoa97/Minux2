//! Names of files. Suggested ones come from programs, and those have them from strangers.

use alloc::string::String;

/// How long the name of a file can be, in bytes.
pub const MAX_NAME: usize = 255;

/// How long a suggested one can be. Longer ones don't fit in the window.
const MAX_SUGGESTED: usize = 120;
/// How long the last part of that can be, with its dot, to stay when the rest is cut off.
const MAX_ENDING: usize = 16;

/// For when nothing else is left.
const FALLBACK: &str = "download";

/// Characters that nobody sees, or that change the order of others. With them,
/// `song\u{202e}3pm.elf` looks like `songfle.mp3`.
fn is_sneaky(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}')
}

/// Makes a harmless name from whatever a program suggests: no directories, not hidden,
/// nothing that a command would take for an option, and not too long.
pub fn clean(suggestion: &[u8]) -> String {
    let text = String::from_utf8_lossy(suggestion);
    // Some web sites send paths from Windows.
    let last = text.rsplit(['/', '\\']).next().unwrap_or("");
    let mut name = String::new();
    for c in last.chars().filter(|c| !is_sneaky(*c)) {
        name.push(if c.is_whitespace() { ' ' } else { c });
    }
    let start = |c: char| c.is_whitespace() || c == '.' || c == '-';
    let name = name.trim_start_matches(start).trim_end();
    if name.is_empty() {
        return FALLBACK.into();
    }
    if name.len() <= MAX_SUGGESTED {
        return name.into();
    }
    let ending = name.rfind('.').map_or("", |dot| &name[dot..]);
    let ending = if ending.len() <= MAX_ENDING {
        ending
    } else {
        ""
    };
    let rest = &name[..name.floor_char_boundary(MAX_SUGGESTED - ending.len())];
    [rest, ending].concat()
}

/// Whether someone can call a file that. Otherwise, returns why not.
pub fn check(name: &str) -> Result<(), &'static str> {
    if name.is_empty() {
        Err("It needs a name.")
    } else if name == "." || name == ".." {
        Err("Only directories have that name.")
    } else if name.contains(['/', '\0']) {
        Err("A name can't have a / in it.")
    } else if name.len() > MAX_NAME {
        Err("This name is too long.")
    } else {
        Ok(())
    }
}
