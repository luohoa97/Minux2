//! What the portal says on the bus, without the bus or the picker: it reads the calls that
//! programs make, and writes the answers.
//!
//! This is `org.freedesktop.portal.FileChooser` of
//! [xdg-desktop-portal](https://flatpak.github.io/xdg-desktop-portal/docs/), which GTK and
//! others use. A call returns the path of a request at once. Later, a signal from that path
//! says what the user picked.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

#[cfg(test)]
mod tests;

use alloc::{format, string::String, vec::Vec};
use bus_core::{
    BUS, PICKER,
    wire::{Kind, Message, Value},
};

pub const NAME: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const FILE_CHOOSER: &str = "org.freedesktop.portal.FileChooser";
const REQUEST: &str = "org.freedesktop.portal.Request";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// The version of the interface that this is. GTK wants at least 3.
const VERSION: u32 = 3;

/// No token is longer. The rest is cut off.
const MAX_TOKEN: usize = 64;

/// What the user is asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Open,
    /// With the name that the program suggests.
    Save(Vec<u8>),
    /// Something that the picker doesn't have, such as directories.
    Unknown,
}

/// What a message to the portal is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incoming {
    /// The program wants the user to pick a file. The handle is the path of the request.
    Ask {
        handle: String,
        what: What,
    },
    /// The program doesn't want that any more.
    Close {
        handle: String,
    },
    /// Only this has to go back.
    Answer(Message),
    Nothing,
}

/// How a request went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome<'a> {
    /// The path of the file, for the program that asked.
    Picked(&'a str),
    Cancelled,
    Failed,
}

fn answer(to: &Message, kind: Kind) -> Message {
    let mut answer = Message::new(kind);
    answer.reply_to = Some(to.serial);
    answer.destination.clone_from(&to.sender);
    answer
}

fn error(to: &Message, name: &str, why: &str) -> Message {
    let mut answer = answer(to, Kind::Error);
    answer.error = Some(format!("{BUS}.Error.{name}"));
    answer.with_strings(&[why])
}

/// Returns the answer to a call that is done.
pub fn done(to: &Message) -> Message {
    answer(to, Kind::Return)
}

/// Returns the answer that says where the signal will come from.
pub fn accepted(to: &Message, handle: &str) -> Message {
    done(to).with_path(handle)
}

/// Reads a message for the portal.
pub fn read(message: &Message) -> Incoming {
    if message.kind != Kind::Call {
        return Incoming::Nothing;
    }
    let path = message.path.as_deref().unwrap_or_default();
    let interface = message.interface.as_deref().unwrap_or_default();
    let member = message.member.as_deref().unwrap_or_default();
    match (interface, member, &*message.signature) {
        ("org.freedesktop.DBus.Peer", "Ping", "") => Incoming::Answer(done(message)),
        (REQUEST, "Close", "") => Incoming::Close {
            handle: path.into(),
        },
        (PROPERTIES, "Get", "ss") if path == PATH => {
            let text = |number| message.text(number).map(|(text, _)| text);
            Incoming::Answer(match (text(0), text(1)) {
                (Some(FILE_CHOOSER), Some("version")) => {
                    done(message).with_variant(Value::Number(VERSION))
                }
                _ => error(message, "InvalidArgs", "the portal has no such property"),
            })
        }
        (PROPERTIES, "GetAll", "s") if path == PATH => {
            let is_ours = message.text(0) == Some((FILE_CHOOSER, false));
            let version = [("version", Value::Number(VERSION))];
            let all = if is_ours { &version[..] } else { &[] };
            Incoming::Answer(done(message).with_dictionary(all))
        }
        (FILE_CHOOSER, "OpenFile" | "SaveFile" | "SaveFiles", "ssa{sv}") if path == PATH => {
            ask(message, member).unwrap_or_else(|| {
                Incoming::Answer(error(message, "InvalidArgs", "the options make no sense"))
            })
        }
        _ => Incoming::Answer(error(
            message,
            "UnknownMethod",
            "of the portals, there is only the one for files",
        )),
    }
}

fn ask(message: &Message, member: &str) -> Option<Incoming> {
    let mut reader = message.reader();
    // The window of the program, and a title. The picker says itself who asks and for what.
    reader.string().ok()?;
    reader.string().ok()?;
    let mut token = "minux";
    let mut directory = false;
    let mut name = None;
    let mut file = None;
    let options = reader.dictionary(|key, kind, mut value| match (key, kind) {
        ("handle_token", "s") => token = value.string().unwrap_or(token),
        ("directory", "b") => directory = value.u32().is_ok_and(|value| value != 0),
        ("current_name", "s") => name = value.string().ok(),
        ("current_file", "ay") => file = value.bytes().ok(),
        // Several files are allowed then, but one is fine too. The same goes for the rest,
        // such as what files the program would like.
        _ => {}
    });
    options.ok()?;
    let what = match member {
        "OpenFile" if !directory => What::Open,
        "SaveFile" => {
            // The picker takes only the last part of a path, which ends with a zero here.
            let file = file.unwrap_or_default();
            let file = file.strip_suffix(b"\0").unwrap_or(file);
            What::Save(name.map_or(file, str::as_bytes).into())
        }
        _ => What::Unknown,
    };
    Some(Incoming::Ask {
        handle: handle(message.sender.as_deref()?, token),
        what,
    })
}

/// The path of a request, by the rules of the interface. So the program knows it before the
/// answer, and can't miss the signal.
fn handle(sender: &str, token: &str) -> String {
    let sender = sender.trim_start_matches(':').replace('.', "_");
    let is_fine = |c: &char| c.is_ascii_alphanumeric() || *c == '_';
    let token: String = token.chars().filter(is_fine).take(MAX_TOKEN).collect();
    let token = if token.is_empty() { "minux" } else { &token };
    format!("{PATH}/request/{sender}/{token}")
}

/// Returns the signal that ends a request.
pub fn response(to: &str, handle: &str, outcome: Outcome) -> Message {
    let mut signal = Message::new(Kind::Signal);
    signal.path = Some(handle.into());
    signal.interface = Some(REQUEST.into());
    signal.member = Some("Response".into());
    signal.destination = Some(to.into());
    let (code, uri) = match outcome {
        Outcome::Picked(path) => (0, Some(uri(path))),
        Outcome::Cancelled => (1, None),
        Outcome::Failed => (2, None),
    };
    let uris: Vec<_> = uri.iter().map(|uri| &**uri).collect();
    // GTK expects the list also when nobody picked anything.
    let results = [("uris", Value::Strings(&uris))];
    signal.with_number(code).with_dictionary(&results)
}

fn uri(path: &str) -> String {
    let mut uri = String::from("file://");
    for byte in path.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'.' | b'_' | b'~' => {
                uri.push(byte.into());
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

/// Returns a call of the bus itself.
pub fn call_bus(member: &str) -> Message {
    let mut call = Message::new(Kind::Call);
    call.flags = 0;
    call.destination = Some(BUS.into());
    call.path = Some("/org/freedesktop/DBus".into());
    call.interface = Some(BUS.into());
    call.member = Some(member.into());
    call
}

/// The number by which the picker knows a program, from the bus's answer to
/// `GetConnectionCredentials`. Those that may not ask for files have none.
pub fn number_in(answer: &Message) -> Option<u64> {
    if answer.sender.as_deref() != Some(BUS) || answer.signature != "a{sv}" {
        return None;
    }
    let mut number = None;
    let read = answer.reader().dictionary(|key, kind, mut value| {
        if (key, kind) == (PICKER, "t") {
            number = value.u64().ok();
        }
    });
    read.ok().and(number)
}
