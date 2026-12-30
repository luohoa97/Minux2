//! What the picker says on the bus if the desktop has a window of its own for files, and what
//! it makes of the answers.
//!
//! That is `org.freedesktop.impl.portal.FileChooser`, see [`bus_core::desktop`]. The desktop
//! only shows the window, and says which path the user picked.

use crate::{Dialog, check, directory_of};
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use bus_core::{
    desktop::{self, Response},
    value::Value,
    wire::Message,
};

/// Who shows the window. It's KDE's name, and only its own service may have it.
pub const NAME: &str = "org.freedesktop.impl.portal.desktop.kde";
const FILE_CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";

/// How the user answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The path of the file or directory, from the user's own directory.
    Picked(String),
    /// It isn't in there, or in a hidden directory.
    Elsewhere,
    Cancelled,
    /// Nobody shows windows yet.
    NotThere,
    Failed,
}

fn title(dialog: &Dialog) -> String {
    let title = dialog.question();
    match dialog.message() {
        "" => title,
        message => format!("{message} {title}"),
    }
}

/// Returns the call that opens a window for this. `home` is the whole path of the user's own
/// directory.
pub fn show(dialog: &Dialog, home: &str, number: u64) -> Message {
    let mut folder = home.to_string();
    if !dialog.is_at_top() {
        folder.push('/');
        folder.push_str(&dialog.directory());
    }
    let folder = [folder.as_bytes(), b"\0"].concat();
    let mut options = Vec::from([("current_folder", Value::Bytes(folder))]);
    if dialog.wants_directory() {
        options.push(("directory", Value::Bool(true)));
        // No choices. But if they're there, KDE shows the window that it has for files, and
        // otherwise Qt's.
        options.push(("choices", Value::List("(ssa(ss)s)", Vec::new())));
    }
    let member = if dialog.opens() {
        "OpenFile"
    } else {
        options.push(("current_name", Value::text(dialog.name.text())));
        "SaveFile"
    };
    let options = options
        .into_iter()
        .map(|(key, value)| Value::entry(Value::text(key), value.variant()));
    desktop::open(NAME, FILE_CHOOSER, member, number)
        .with_strings(&[&title(dialog)])
        .with(&Value::List("{sv}", options.collect()))
}

/// Reads the answer to [`show`]. `is_directory` says whether that asked for one.
pub fn read(answer: &Message, home: &str, is_directory: bool) -> Outcome {
    let mut reader = match desktop::response(answer) {
        Response::Done(reader) => reader,
        Response::Cancelled => return Outcome::Cancelled,
        Response::NotThere => return Outcome::NotThere,
        Response::Failed => return Outcome::Failed,
    };
    let mut picked = None;
    let read = reader.dictionary(|key, kind, mut value| {
        if (key, kind) == ("uris", "as") && value.u32().is_ok_and(|length| length > 0) {
            picked = value.string().ok();
        }
    });
    match (read, picked) {
        (Ok(()), Some(uri)) => {
            let path = if is_directory {
                // Nothing in a hidden one either, as for files.
                let uri = uri.strip_suffix('/').unwrap_or(uri);
                path_in(uri, home)
                    .filter(|path| directory_of(&[path, "/"].concat().into_bytes()) == path)
            } else {
                path_in(uri, home)
            };
            path.map_or(Outcome::Elsewhere, Outcome::Picked)
        }
        _ => Outcome::Failed,
    }
}

/// The path from the user's own directory, if the address is that of a file in there.
fn path_in(uri: &str, home: &str) -> Option<String> {
    let path = decode(uri.strip_prefix("file://")?)?;
    let path = path.strip_prefix(home)?.strip_prefix('/')?;
    let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
    let is_fine =
        check(name).is_ok() && !path.starts_with('/') && directory_of(path.as_bytes()) == directory;
    is_fine.then(|| path.into())
}

/// Replaces `%20` and the like by what they stand for.
fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'%' => {
                let mut digit = || char::from(rest.next()?).to_digit(16);
                (digit()? * 16 + digit()?) as u8
            }
            other => other,
        });
    }
    String::from_utf8(bytes).ok()
}
