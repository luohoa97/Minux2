//! The words of a question.

use crate::{Program, Record};
use alloc::{format, string::String};
use start_page::{Needs, Network, Want};

/// Runs `f` with what a line stands for.
pub(crate) fn with_want<R>(line: &str, f: impl FnOnce(Want) -> R) -> Option<R> {
    let needs = Needs::parse(line).ok()?.for_download();
    needs.wants().next().map(f)
}

/// What the window shows, a line for each: the title, where the program is, a warning that
/// can be empty, and what it wants. The record says what the program may do already.
pub fn question(program: &Program, want: &str, record: Option<&Record>) -> Option<String> {
    let Program { name, path, .. } = program;
    let may = |is_meant: fn(&Want) -> bool| {
        let mut allowed = record.into_iter().flat_map(Record::allowed);
        allowed.any(|line| with_want(line, |want| is_meant(&want)) == Some(true))
    };
    let warning = with_want(want, |want| match want {
        Want::Network(_) if may(|want| matches!(want, Want::Directory { .. })) => {
            "It can see files of yours, so it could send them to anyone."
        }
        Want::Directory { .. } if may(|want| matches!(want, Want::Network(_))) => {
            "It can use the internet, so it could send them to anyone."
        }
        _ => "",
    })?;
    let sentence = with_want(want, sentence)?;
    // Its name can be anything, and the path says more.
    Some(format!(
        "Allow {name} to do this?\nA downloaded program: {path}\n{warning}\n{sentence}"
    ))
}

fn sentence(want: Want) -> String {
    match want {
        Want::Network(Network::Internet) => "Use the internet".into(),
        Want::Network(_) => "Use the internet, but only the hosts you type after its name".into(),
        Want::Directory {
            path: "",
            only_read: true,
        } => {
            "See all your files, except hidden ones and those of other programs. It can't change them"
                .into()
        }
        Want::Directory {
            path,
            only_read: true,
        } => format!("See everything in ~/{path}. It can't change anything there"),
        Want::Directory { path: "", .. } => {
            "See, change and delete all your files, except hidden ones and those of other programs"
                .into()
        }
        Want::Directory { path, .. } => format!("See, change and delete everything in ~/{path}"),
        // It can't see what others draw, but there is one card for all.
        Want::Gpu => {
            "Use the graphics card, which is faster. A broken program could freeze the screen"
                .into()
        }
    }
}

/// The want in a few words, for a list.
pub(crate) fn summary(want: Want) -> String {
    match want {
        Want::Network(Network::Internet) => "the internet".into(),
        Want::Network(_) => "hosts in its arguments".into(),
        Want::Directory { path, only_read } => {
            let slash = if path.is_empty() { "" } else { "/" };
            let read = if only_read { " (only to read)" } else { "" };
            format!("~{slash}{path}{read}")
        }
        Want::Gpu => "the graphics card".into(),
    }
}
