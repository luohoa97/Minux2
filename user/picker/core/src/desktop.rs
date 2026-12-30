//! What the picker says on the bus if the desktop has a window of its own for files, and what
//! it makes of the answers.
//!
//! That is `org.freedesktop.impl.portal.FileChooser` of
//! [xdg-desktop-portal](https://flatpak.github.io/xdg-desktop-portal/docs/), which KDE, GNOME
//! and others have. The desktop only shows the window, and says which path the user picked.

use crate::{Dialog, check, directory_of};
use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};
use bus_core::{
    BUS,
    value::Value,
    wire::{Kind, Message},
};

/// Who shows the window. It's KDE's name, and only its own service may have it.
const NAME: &str = "org.freedesktop.impl.portal.desktop.kde";
const PATH: &str = "/org/freedesktop/portal/desktop";
const FILE_CHOOSER: &str = "org.freedesktop.impl.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.impl.portal.Request";

/// How the user answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The path of the file, from the user's own directory.
    Picked(String),
    /// It isn't in there, or in a hidden directory.
    Elsewhere,
    Cancelled,
    /// Nobody shows windows yet.
    NotThere,
    Failed,
}

fn call(path: &str, interface: &str, member: &str) -> Message {
    let mut call = Message::new(Kind::Call);
    call.flags = 0;
    call.destination = Some(NAME.into());
    call.path = Some(path.into());
    call.interface = Some(interface.into());
    call.member = Some(member.into());
    call
}

/// The path of a request, for the window with this number.
fn handle(number: u64) -> String {
    format!("{PATH}/request/minux/{number}")
}

fn title(dialog: &Dialog) -> String {
    let what = if dialog.opens() { "open" } else { "save" };
    let title = format!("{} wants to {what} a file", dialog.program());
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
    let member = if dialog.opens() {
        "OpenFile"
    } else {
        options.push(("current_name", Value::text(dialog.name.text())));
        "SaveFile"
    };
    let options = options
        .into_iter()
        .map(|(key, value)| Value::entry(Value::text(key), value.variant()));
    call(PATH, FILE_CHOOSER, member)
        .with_path(&handle(number))
        // The program and its window. The title says who asks, as the system calls it.
        .with_strings(&["", "", &title(dialog)])
        .with(&Value::List("{sv}", options.collect()))
}

/// Returns the call that closes the window.
pub fn close(number: u64) -> Message {
    call(&handle(number), REQUEST, "Close")
}

/// Reads the answer to [`show`].
pub fn read(answer: &Message, home: &str) -> Outcome {
    if answer.kind != Kind::Return {
        let name = answer.error.as_deref().unwrap_or_default();
        return match name.strip_prefix(BUS) {
            Some(".Error.ServiceUnknown") => Outcome::NotThere,
            _ => Outcome::Failed,
        };
    }
    if answer.signature != "ua{sv}" {
        return Outcome::Failed;
    }
    let mut reader = answer.reader();
    match reader.u32() {
        Ok(0) => {}
        Ok(1) => return Outcome::Cancelled,
        _ => return Outcome::Failed,
    }
    let mut picked = None;
    let read = reader.dictionary(|key, kind, mut value| {
        if (key, kind) == ("uris", "as") && value.u32().is_ok_and(|length| length > 0) {
            picked = value.string().ok();
        }
    });
    match (read, picked) {
        (Ok(()), Some(uri)) => path_in(uri, home).map_or(Outcome::Elsewhere, Outcome::Picked),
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
