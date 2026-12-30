//! The answers about one program, as a file. Its name is the program's id.

use crate::{
    Program,
    program::is_want,
    question::{summary, with_want},
};
use alloc::{format, string::String, vec::Vec};
use start_page::Want;

/// Whatever has no such line at its end wasn't written completely.
const END: &str = "end\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub program: Program,
    /// What it wanted, and whether it may.
    answers: Vec<(String, bool)>,
}

impl Record {
    pub fn new(program: Program) -> Self {
        Self {
            program,
            answers: Vec::new(),
        }
    }

    /// What the user said about this. A yes to a directory is one to everything in it, and
    /// counts more than what they said about a part of it before. One to only reading it is none
    /// to changing it.
    pub fn answer(&self, want: &str) -> Option<bool> {
        if self.allowed().any(|allowed| covers(allowed, want)) {
            return Some(true);
        }
        let mut same = self.answers.iter().filter(|(other, _)| other == want);
        same.next().map(|(_, is_allowed)| *is_allowed)
    }

    pub fn set(&mut self, want: &str, is_allowed: bool) {
        self.answers
            .retain(|(old, _)| old != want && !(is_allowed && covers(want, old)));
        self.answers.push((want.into(), is_allowed));
    }

    /// The lines that the user said yes to.
    pub(crate) fn allowed(&self) -> impl Iterator<Item = &str> {
        let allowed = self.answers.iter().filter(|(_, is_allowed)| *is_allowed);
        allowed.map(|(want, _)| want.as_str())
    }

    pub fn text(&self) -> String {
        let mut text = self.program.text();
        for (want, is_allowed) in &self.answers {
            text += &format!("{} {want}\n", if *is_allowed { "yes" } else { "no" });
        }
        text + END
    }

    /// Reads the file with this name. If it's damaged or says that it's about another
    /// program, there are no answers, and the user hears the questions again.
    pub fn parse(name: &str, text: &str) -> Option<Self> {
        let (program, rest) = Program::take(text)?;
        if program.id != name {
            return None;
        }
        let answers = rest.strip_suffix(END)?.lines().map(|line| {
            let (answer, want) = line.split_once(' ')?;
            let is_allowed = match answer {
                "yes" => true,
                "no" => false,
                _ => return None,
            };
            is_want(want).then(|| (want.into(), is_allowed))
        });
        Some(Self {
            program,
            answers: answers.collect::<Option<_>>()?,
        })
    }
}

/// Whether a yes to one line is one to the other as well.
fn covers(one: &str, other: &str) -> bool {
    let inside = with_want(one, |one| {
        with_want(other, |other| match (one, other) {
            (
                Want::Directory {
                    path: one,
                    only_read,
                },
                Want::Directory {
                    path: other,
                    only_read: other_only_reads,
                },
            ) => {
                let rest = other.strip_prefix(one);
                let is_inside = one.is_empty()
                    || rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
                // Who may only look hasn't been allowed to change anything.
                is_inside && (!only_read || other_only_reads)
            }
            (one, other) => one == other,
        })
    });
    inside.flatten() == Some(true)
}

/// A line for each answer, sorted by the program's name, with tabs between that, the answer,
/// the path and what it wanted.
pub fn list(records: &[Record]) -> String {
    let mut all: Vec<_> = records.iter().collect();
    all.sort_by_key(|record| (&record.program.name, &record.program.path));
    let lines = all.into_iter().flat_map(|record| {
        let Program { name, path, .. } = &record.program;
        record.answers.iter().map(move |(want, is_allowed)| {
            let answer = if *is_allowed { "yes" } else { "no" };
            let want = with_want(want, summary).unwrap_or_default();
            format!("{name}\t{answer}\t{path}\t{want}\n")
        })
    });
    lines.collect()
}
