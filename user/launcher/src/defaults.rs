//! What people chose for the whole desktop, from the usual files for that: the programs for
//! something, such as the browser, and whether it's dark.

use alloc::{string::String, vec, vec::Vec};
use core::ffi::{CStr, c_char, c_int, c_void};

unsafe extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
    fn open(path: *const c_char, flags: c_int, ...) -> c_int;
    fn read(file: c_int, to: *mut c_void, size: usize) -> isize;
    fn close(file: c_int) -> c_int;
}

/// What people chose comes before what the system says.
const LISTS: [(&CStr, &str); 2] = [
    (c"HOME", "/.config/mimeapps.list"),
    (c"XDG_CONFIG_DIRS", "/mimeapps.list"),
];
/// The system's programs come before those that people installed.
const PROGRAMS: [(Option<&CStr>, &str); 3] = [
    (None, "/usr/share/applications/"),
    (Some(c"HOME"), "/.local/hatpak/share/applications/"),
    (None, "/var/lib/hatpak/share/applications/"),
];
/// No such file is larger, unless something is wrong with it.
const MOST: usize = 64 << 10;

/// The name of the program that opens this type of file or address.
pub fn program_for(kind: &str) -> Option<String> {
    let mut lists = LISTS
        .iter()
        .flat_map(|(start, rest)| paths(start, rest))
        .filter_map(|path| contents(&path));
    lists.find_map(|list| {
        let chosen = value(&list, "[Default Applications]", kind)?;
        // The first one that is there.
        let mut chosen = chosen.split(';').filter(|name| !name.contains('/'));
        chosen.find_map(|name| {
            let file = PROGRAMS.iter().find_map(|(start, rest)| {
                let start = start.map_or(Some(""), variable)?;
                contents(&[start, rest, name.trim()].concat())
            })?;
            let command = value(&file, "[Desktop Entry]", "Exec")?;
            let program = command.split_whitespace().next()?;
            program.rsplit('/').next().map(String::from)
        })
    })
}

/// Whether KDE's colors are dark, if the user has KDE. Only a few programs may read its
/// settings, but all may know this.
pub fn is_dark() -> Option<bool> {
    let mut settings = paths(c"XDG_CONFIG_DIRS", "/kdeglobals")
        .into_iter()
        .filter_map(|path| contents(&path));
    settings.find_map(|settings| {
        window_is_dark(&settings).or_else(|| {
            let name = value(&settings, "[General]", "ColorScheme")?;
            if name.contains('/') {
                return None;
            }
            let path = ["/usr/share/color-schemes/", name, ".colors"].concat();
            window_is_dark(&contents(&path)?)
        })
    })
}

fn window_is_dark(colors: &str) -> Option<bool> {
    let color = value(colors, "[Colors:Window]", "BackgroundNormal")?;
    let mut parts = color.split(',').map(|part| part.trim().parse::<u8>());
    let mut next = || Some(u32::from(parts.next()?.ok()?));
    let (red, green, blue) = (next()?, next()?, next()?);
    // How bright they look to people, of 1000 times 255.
    Some(299 * red + 587 * green + 114 * blue < 127_500)
}

/// The files with this name in all directories that a variable lists.
fn paths(directories: &CStr, name: &str) -> Vec<String> {
    let directories = variable(directories).unwrap_or("").split(':');
    let directories = directories.filter(|directory| !directory.is_empty());
    directories
        .map(|directory| [directory, name].concat())
        .collect()
}

/// A variable from the environment.
fn variable(name: &CStr) -> Option<&'static str> {
    // SAFETY: it's a C string, and nothing changes the environment.
    unsafe {
        let value = getenv(name.as_ptr());
        if value.is_null() {
            return None;
        }
        CStr::from_ptr(value).to_str().ok()
    }
}

/// The value of a key in a group of such a file.
fn value<'a>(text: &'a str, group: &str, key: &str) -> Option<&'a str> {
    let lines = text.lines().map(str::trim);
    let group = lines.skip_while(|line| *line != group).skip(1);
    let mut group = group.take_while(|line| !line.starts_with('['));
    group.find_map(|line| {
        let (name, value) = line.split_once('=')?;
        (name.trim_end() == key).then_some(value.trim_start())
    })
}

fn contents(path: &str) -> Option<String> {
    let path = [path, "\0"].concat();
    let mut bytes = vec![0; MOST];
    let mut length = 0;
    // SAFETY: the path is a C string, and there is room for what this reads.
    unsafe {
        let file = open(path.as_ptr().cast(), 0);
        if file < 0 {
            return None;
        }
        while let count @ 1.. = read(file, bytes[length..].as_mut_ptr().cast(), MOST - length) {
            length += count as usize;
        }
        close(file);
    }
    bytes.truncate(length);
    String::from_utf8(bytes).ok()
}
