//! What the window shows.

use crate::{Entry, check, clean};
use alloc::{
    string::{String, ToString},
    vec::Vec,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub is_directory: bool,
}

pub struct Dialog {
    /// Whether it's about a file that is there, instead of one to save in.
    opens: bool,
    /// Whether that is a directory.
    wants_directory: bool,
    /// Who asks, as the system calls it.
    program: String,
    pub name: Entry,
    /// The names of the directories that lead there from the user's own.
    place: Vec<String>,
    items: Vec<Item>,
    /// Below the name: what went wrong, or a question.
    message: String,
    /// The message asks whether to replace the file with this name.
    asks_to_replace: bool,
    /// What is in that file stays, and the program only changes it.
    keeps: bool,
}

impl Dialog {
    /// Asks where to save something. Starts in this directory of the user's own one.
    pub fn new(program: String, suggestion: &[u8], place: &str) -> Self {
        Self::with_name(program, clean(suggestion), place)
    }

    /// The same, but if there is such a file already, what is in it stays.
    pub fn keeping(self) -> Self {
        Self {
            keeps: true,
            ..self
        }
    }

    /// Asks what to open, starting with the file of this name, if it has one.
    pub fn to_open_named(program: String, suggestion: &[u8], place: &str) -> Self {
        let name = match suggestion {
            [] | [.., b'/'] => String::new(),
            _ => clean(suggestion),
        };
        Self {
            opens: true,
            ..Self::with_name(program, name, place)
        }
    }

    /// Asks what to open.
    pub fn to_open(program: String, place: &str) -> Self {
        Self {
            opens: true,
            ..Self::with_name(program, String::new(), place)
        }
    }

    /// Asks for a directory.
    pub fn to_open_directory(program: String, place: &str) -> Self {
        Self {
            wants_directory: true,
            ..Self::to_open(program, place)
        }
    }

    fn with_name(program: String, name: String, place: &str) -> Self {
        let parts = place.split('/').filter(|part| !part.is_empty());
        Self {
            opens: false,
            wants_directory: false,
            program,
            name: Entry::new(name),
            place: parts.map(ToString::to_string).collect(),
            items: Vec::new(),
            message: String::new(),
            asks_to_replace: false,
            keeps: false,
        }
    }

    pub fn program(&self) -> &str {
        &self.program
    }

    pub fn opens(&self) -> bool {
        self.opens
    }

    pub fn wants_directory(&self) -> bool {
        self.wants_directory
    }

    /// What the program wants to do.
    pub fn question(&self) -> String {
        let what = match (self.opens, self.wants_directory) {
            (_, true) => "use a folder",
            (true, false) => "open a file",
            (false, false) => "save a file",
        };
        [&self.program, " wants to ", what].concat()
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn asks_to_replace(&self) -> bool {
        self.asks_to_replace
    }

    pub fn keeps(&self) -> bool {
        self.keeps
    }

    pub fn is_at_top(&self) -> bool {
        self.place.is_empty()
    }

    /// The path of the directory, from the user's own one.
    pub fn directory(&self) -> String {
        self.place.join("/")
    }

    /// The path of the file, once its name is fine. Otherwise, the message says why not. For a
    /// directory, it's the one that the window shows, unless there is a name.
    pub fn file(&mut self) -> Option<String> {
        if self.wants_directory && self.name.text().is_empty() {
            if self.is_at_top() {
                self.say("Pick a folder in your own directory.");
                return None;
            }
            return Some(self.directory());
        }
        if let Err(why) = check(self.name.text()) {
            self.say(why);
            return None;
        }
        let mut parts = self.place.clone();
        parts.push(self.name.text().into());
        Some(parts.join("/"))
    }

    /// Goes to the directory above. Never leaves the user's own one.
    pub fn go_up(&mut self) {
        self.place.pop();
        self.changed();
    }

    /// Goes into a directory, or takes the name of a file. Returns whether it's another
    /// directory now.
    pub fn choose(&mut self, item: usize) -> bool {
        let Some(item) = self.items.get(item).cloned() else {
            return false;
        };
        self.changed();
        if item.is_directory {
            self.place.push(item.name);
        } else if !self.wants_directory {
            self.name = Entry::new(item.name);
        }
        item.is_directory
    }

    /// Takes what is in the directory. Directories come first, and hidden files not at all.
    pub fn show(&mut self, mut items: Vec<Item>) {
        items.retain(|item| !item.name.starts_with('.'));
        items.sort_by_cached_key(|item| {
            let name = item.name.to_lowercase();
            (!item.is_directory, name, item.name.clone())
        });
        self.items = items;
    }

    pub fn say(&mut self, message: &str) {
        self.message = message.into();
        self.asks_to_replace = false;
    }

    /// There is a file with this name.
    pub fn ask_to_replace(&mut self) {
        let what = if self.keeps { "Change" } else { "Replace" };
        self.message = [what, " the ", self.name.text(), " that is there?"].concat();
        self.asks_to_replace = true;
    }

    /// The name or the directory is another one, so what the message says is old. A yes to
    /// replace one file must not count for another.
    pub fn changed(&mut self) {
        self.say("");
    }
}
