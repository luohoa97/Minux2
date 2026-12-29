//! The programs that people chose for something, such as the browser, from the usual files for
//! that: `mimeapps.list` and the `.desktop` files.

use alloc::{string::String, vec::Vec};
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
const PROGRAMS: &str = "/usr/share/applications/";
/// No such file is larger, unless something is wrong with it.
const MOST: usize = 64 << 10;

/// The name of the program that opens this type of file or address.
pub fn program_for(kind: &str) -> Option<String> {
    let mut lists = LISTS.iter().filter_map(|(variable, rest)| {
        // SAFETY: it's a C string, and nothing changes the environment.
        let start = unsafe {
            let start = getenv(variable.as_ptr());
            if start.is_null() {
                return None;
            }
            CStr::from_ptr(start)
        };
        contents(&[start.to_str().ok()?, rest].concat())
    });
    lists.find_map(|list| {
        let chosen = value(&list, "[Default Applications]", kind)?;
        // The first one that is there.
        let mut chosen = chosen.split(';').filter(|name| !name.contains('/'));
        chosen.find_map(|name| {
            let file = contents(&[PROGRAMS, name.trim()].concat())?;
            let command = value(&file, "[Desktop Entry]", "Exec")?;
            let program = command.split_whitespace().next()?;
            program.rsplit('/').next().map(String::from)
        })
    })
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
    let mut bytes = Vec::new();
    bytes.resize(MOST, 0);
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
