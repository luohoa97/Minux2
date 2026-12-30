//! The words of a question about something that a program of the system wants to do.

use accounts_protocol::{Action, REMOVE, flags};
use alloc::{format, string::String};

/// What the window shows, in the same form as [`question`](crate::question). The name has only
/// plain letters, see [`Action::from_words`].
pub fn question_about(action: Action) -> String {
    let (name, what, flags) = match &action {
        Action::User { name, what, flags } => (name.as_str(), *what, *flags),
        Action::Program { name, installs } => return about_program(name.as_str(), *installs),
    };
    let has = |flag| flags & flag != 0;
    let (title, warning, lines) = if what == REMOVE {
        let title = format!("Remove the user {name}?");
        match has(flags::WITH_HOME) {
            true => (
                title,
                "Nothing can bring the files back.",
                "Delete the account and all files in its home".into(),
            ),
            false => (title, "", "Delete the account, but keep its files".into()),
        }
    } else {
        let mut lines = String::from("Make an account");
        if has(flags::MANAGES) {
            lines += "\nLet this user add and remove others";
        }
        if has(flags::WITH_HOME) {
            lines += "\nHand over the home that is there already, with all files in it";
        }
        (format!("Add the user {name}?"), "", lines)
    };
    format!("{title}\nThis changes who can use this computer\n{warning}\n{lines}")
}

fn about_program(name: &str, installs: bool) -> String {
    let (what, line) = match installs {
        true => (
            "Install",
            "Add it for every user. Each still decides what it may do",
        ),
        false => (
            "Remove",
            "Take it from every user. What they saved with it stays",
        ),
    };
    format!("{what} {name} for everyone?\nThis changes the programs of all users\n\n{line}")
}
