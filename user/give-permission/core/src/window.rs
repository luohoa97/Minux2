//! What the desktop hears on the bus if it draws the questions itself, and what its answers
//! mean.
//!
//! That is `org.freedesktop.impl.portal.Access`, see [`bus_core::desktop`]. KDE, GNOME and
//! others have it.

use alloc::{string::String, vec::Vec};
use bus_core::{
    desktop::{self, Response},
    value::Value,
    wire::Message,
};

/// Who shows the question. Only that service may have this name, and only the one that asks may
/// call it.
pub const NAME: &str = "org.freedesktop.impl.portal.desktop.kde.questions";
const ACCESS: &str = "org.freedesktop.impl.portal.Access";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Allowed,
    Denied,
    /// Nobody shows windows yet.
    NotThere,
    /// Not now, or something ended the window.
    Nothing,
}

/// Desktops can read a title as HTML, and the name of a program can be anything.
fn plain(text: &str) -> String {
    let text = text.replace('&', "&amp;");
    text.replace('<', "&lt;").replace('>', "&gt;")
}

/// Returns the call that opens the window with this number. The text is what
/// [`question`](crate::question) makes.
pub fn show(text: &str, number: u64) -> Message {
    let mut lines = text.lines();
    let mut next = || lines.next().unwrap_or_default();
    let (title, origin, warning) = (plain(next()), plain(next()), next());
    let mut body: Vec<_> = lines.collect();
    if !warning.is_empty() {
        body.extend(["", warning]);
    }
    let options = [("grant_label", "Allow"), ("deny_label", "Don't Allow")];
    let options =
        options.map(|(key, value)| Value::entry(Value::text(key), Value::text(value).variant()));
    desktop::open(NAME, ACCESS, "AccessDialog", number)
        .with_strings(&[&title, &origin, &body.join("\n")])
        .with(&Value::List("{sv}", options.into()))
}

/// Reads the answer to [`show`].
pub fn read(answer: &Message) -> Outcome {
    match desktop::response(answer) {
        Response::Done(_) => Outcome::Allowed,
        Response::Cancelled => Outcome::Denied,
        Response::NotThere => Outcome::NotThere,
        Response::Failed => Outcome::Nothing,
    }
}
