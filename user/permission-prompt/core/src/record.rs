//! An answer as a file. Its name is the question's id.

use crate::Question;
use alloc::{format, string::String, vec::Vec};

const ALLOWED: &str = "allowed\n";
const DENIED: &str = "denied\n";
/// Whatever has no such line at its end wasn't written completely.
const END: &str = "end\n";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub question: Question,
    pub is_allowed: bool,
}

impl Record {
    pub fn text(&self) -> String {
        let answer = if self.is_allowed { ALLOWED } else { DENIED };
        [answer, &self.question.text(), END].concat()
    }

    /// Reads the file with this name. If it's damaged or says that it's about another
    /// question, there is no answer, and the user hears the question again.
    pub fn parse(name: &str, text: &str) -> Option<Self> {
        let text = text.strip_suffix(END)?;
        let (is_allowed, rest) = match text.strip_prefix(ALLOWED) {
            Some(rest) => (true, rest),
            None => (false, text.strip_prefix(DENIED)?),
        };
        let question = Question::parse(rest).filter(|question| question.id == name)?;
        Some(Self {
            question,
            is_allowed,
        })
    }
}

/// A line for each, sorted by name, with tabs between the program, the answer, the path and
/// what it wanted.
pub fn list(records: &[Record]) -> String {
    let mut all: Vec<_> = records.iter().collect();
    all.sort_by_key(|record| (&record.question.name, &record.question.path));
    let line = |record: &Record| {
        let Question { name, path, .. } = &record.question;
        let answer = if record.is_allowed { "yes" } else { "no" };
        format!("{name}\t{answer}\t{path}\t{}\n", record.question.summary())
    };
    all.into_iter().map(line).collect()
}
