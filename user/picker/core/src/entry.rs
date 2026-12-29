//! One line of text that someone can change.

use alloc::string::String;

pub struct Entry {
    text: String,
    /// In bytes, and always between two characters.
    cursor: usize,
    /// How much of the start is selected. The next key replaces that.
    selected: usize,
}

impl Entry {
    /// Starts with the name selected, but not its ending.
    pub fn new(text: String) -> Self {
        let selected = match text.rfind('.') {
            Some(dot) if dot > 0 => dot,
            _ => text.len(),
        };
        Self {
            text,
            cursor: selected,
            selected,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    /// Returns whether anything was selected.
    fn remove_selected(&mut self) -> bool {
        let had = self.selected > 0;
        self.text.drain(..self.selected);
        self.cursor -= self.selected.min(self.cursor);
        self.selected = 0;
        had
    }

    /// Adds text at the cursor.
    pub fn insert(&mut self, text: &str) {
        self.remove_selected();
        for c in text.chars().filter(|c| !c.is_control()) {
            self.text.insert(self.cursor, c);
            self.cursor += c.len_utf8();
        }
    }

    /// Removes the character before the cursor.
    pub fn backspace(&mut self) {
        if !self.remove_selected() && self.cursor > 0 {
            self.left();
            self.text.remove(self.cursor);
        }
    }

    /// Removes the one after it.
    pub fn delete(&mut self) {
        if !self.remove_selected() && self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    pub fn left(&mut self) {
        self.selected = 0;
        let before = self.text[..self.cursor].chars().next_back();
        self.cursor -= before.map_or(0, char::len_utf8);
    }

    pub fn right(&mut self) {
        self.selected = 0;
        let after = self.text[self.cursor..].chars().next();
        self.cursor += after.map_or(0, char::len_utf8);
    }

    pub fn home(&mut self) {
        self.selected = 0;
        self.cursor = 0;
    }

    pub fn end(&mut self) {
        self.selected = 0;
        self.cursor = self.text.len();
    }
}
