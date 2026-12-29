//! What a program needs, from the small text file beside it. The program that
//! starts it decides whether it gets that.

pub const MAX_FILES: usize = 4;

/// How much of the internet a program needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    Nothing,
    /// `network`: the hosts in its arguments, and no others.
    Named,
    /// `network all`: whatever the one who starts it may reach.
    All,
}

/// One line for each thing. Empty lines and those that start with `#` say
/// nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Needs<'a> {
    /// `program` and a name: runs this one. Without it, that's the program that the
    /// needs are for. So one program can do many things, with only the needs of each.
    pub program: Option<&'a str>,
    /// `window`: a way to open windows.
    pub window: bool,
    /// `console`: the terminal of whoever starts it. Together with `window`, it's
    /// only for when there are no windows.
    pub console: bool,
    /// `memory` and a number: untyped memory, in frames.
    pub memory: u64,
    pub network: Network,
    /// `file` and a name: a file, only to read.
    files: [Option<&'a str>; MAX_FILES],
}

impl<'a> Needs<'a> {
    /// Fails with the number of the first line that it doesn't understand.
    pub fn parse(text: &'a str) -> Result<Self, usize> {
        let mut needs = Self {
            program: None,
            window: false,
            console: false,
            memory: 0,
            network: Network::Nothing,
            files: [None; MAX_FILES],
        };
        for (number, line) in (1_usize..).zip(text.lines()) {
            let line = line.trim();
            if !line.is_empty() && !line.starts_with('#') {
                needs.add(line).ok_or(number)?;
            }
        }
        Ok(needs)
    }

    fn add(&mut self, line: &'a str) -> Option<()> {
        match line.split_once(' ').unwrap_or((line, "")) {
            ("program", name) if !name.is_empty() => self.program = Some(name),
            ("window", "") => self.window = true,
            ("console", "") => self.console = true,
            ("network", "") => self.network = Network::Named,
            ("network", "all") => self.network = Network::All,
            ("memory", frames) => self.memory = frames.parse().ok()?,
            ("file", name) if !name.is_empty() => {
                *self.files.iter_mut().find(|file| file.is_none())? = Some(name);
            }
            _ => return None,
        }
        Some(())
    }

    pub fn files(&self) -> impl Iterator<Item = &'a str> {
        self.files.into_iter().flatten()
    }
}
