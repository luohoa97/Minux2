//! What our services say to a desktop that draws their windows, and how it answers.
//!
//! Those are the interfaces `org.freedesktop.impl.portal.*` of
//! [xdg-desktop-portal](https://flatpak.github.io/xdg-desktop-portal/docs/), which KDE, GNOME
//! and others have. The desktop only shows a window. What an answer means is up to the service.

use crate::{
    BUS,
    wire::{Kind, Message, Reader},
};
use alloc::{format, string::String};

const PATH: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.impl.portal.Request";

/// What an answer starts with.
pub enum Response<'a> {
    Done(Reader<'a>),
    Cancelled,
    /// Nobody has this name yet.
    NotThere,
    /// Something else ended the window.
    Failed,
}

fn call(name: &str, path: &str, interface: &str, member: &str) -> Message {
    let mut call = Message::new(Kind::Call);
    call.flags = 0;
    call.destination = Some(name.into());
    call.path = Some(path.into());
    call.interface = Some(interface.into());
    call.member = Some(member.into());
    call
}

/// The path of a request, for the window with this number.
fn handle(number: u64) -> String {
    format!("{PATH}/request/minux/{number}")
}

/// Starts the call that opens a window. The program with this name shows it. The interface's
/// own arguments come after this.
pub fn open(name: &str, interface: &str, member: &str, number: u64) -> Message {
    call(name, PATH, interface, member)
        .with_path(&handle(number))
        // The program and its window. The title says who asks, as the system calls it.
        .with_strings(&["", ""])
}

/// Returns the call that closes the window.
pub fn close(name: &str, number: u64) -> Message {
    call(name, &handle(number), REQUEST, "Close")
}

/// Reads the start of the answer to [`open`]. A dictionary comes after it.
pub fn response(answer: &Message) -> Response<'_> {
    if answer.kind != Kind::Return {
        let name = answer.error.as_deref().unwrap_or_default();
        return match name.strip_prefix(BUS) {
            Some(".Error.ServiceUnknown") => Response::NotThere,
            _ => Response::Failed,
        };
    }
    if answer.signature != "ua{sv}" {
        return Response::Failed;
    }
    let mut reader = answer.reader();
    match reader.u32() {
        Ok(0) => Response::Done(reader),
        Ok(1) => Response::Cancelled,
        _ => Response::Failed,
    }
}
