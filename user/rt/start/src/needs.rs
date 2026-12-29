//! What a program needs, from the small text file beside it. The program that
//! starts it decides whether it gets that.

use crate::{Arguments, Mode};

pub const MAX_DIRECTORIES: usize = 8;

/// How much of the internet a program needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Network {
    Nothing,
    /// `network`: the hosts in its arguments, and no others.
    Named,
    /// `network www`: the same, and each of them with `www.` in front, or without it if
    /// it has that. That's where many web sites send a program.
    NamedWithWww,
    /// `network internet`: every public computer, but none in the same private network.
    /// For browsers, because nobody knows before where a page leads.
    Internet,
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
    /// `services`: the list of services, only to read.
    pub services: bool,
    /// `programs`: the names of the programs that whoever starts it has started and that
    /// still run. It can't do anything to them.
    pub programs: bool,
    /// `end`: ending those programs whose numbers are in its arguments, if whoever starts
    /// it has started them. It can't reach any other.
    pub end: bool,
    /// `restart`: restarting services.
    pub restart: bool,
    /// `power`: turning the computer off.
    pub power: bool,
    /// `memory`: it may ask for memory while it runs, as much as there is. With a number, it
    /// can have at most so many frames.
    pub memory: Option<u64>,
    pub network: Network,
    /// `sound`: a way to play sound. Nothing can listen.
    pub sound: bool,
    /// `gpu`: the 3D commands of the graphics card. It can't see the screen with them, or
    /// what others draw.
    pub gpu: bool,
    /// `picker`: a way to ask the user where to save something, or what to open. The program
    /// gets only the file that they pick.
    pub picker: bool,
    /// `picker read`: the same, but it can't change what it opens.
    pub picker_only_reads: bool,
    /// `launcher`: a way to start programs that have a window, by their names. Each gets what
    /// its own needs say, and nothing from the one who asked.
    pub launcher: bool,
    /// `directory`: the current directory of whoever starts it, and what is in it.
    pub directory: bool,
    /// The whole text, for the lines with `arguments`.
    text: &'a str,
    /// `directory` and a path: only that directory, with the rights of whoever starts
    /// it. `~/` at the start stands for the user's own directory, and what is in there
    /// is made if it's missing. With `read` after it, the program can't change what is in
    /// there.
    only: [Option<Directory<'a>>; MAX_DIRECTORIES],
    /// `commands` and names: other names for the program. It finds the one that was
    /// used in its first argument.
    commands: &'a str,
}

/// What a line with `directory` and a path asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Directory<'a> {
    pub path: &'a str,
    pub only_read: bool,
}

impl<'a> Needs<'a> {
    /// Fails with the number of the first line that it doesn't understand.
    pub fn parse(text: &'a str) -> Result<Self, usize> {
        let mut needs = Self {
            program: None,
            window: false,
            console: false,
            services: false,
            programs: false,
            end: false,
            restart: false,
            power: false,
            memory: None,
            network: Network::Nothing,
            sound: false,
            gpu: false,
            picker: false,
            picker_only_reads: false,
            launcher: false,
            directory: false,
            text,
            only: [None; MAX_DIRECTORIES],
            commands: "",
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
            ("sound", "") => self.sound = true,
            ("gpu", "") => self.gpu = true,
            ("picker", "") => self.picker = true,
            ("picker", "read") => {
                self.picker = true;
                self.picker_only_reads = true;
            }
            ("launcher", "") => self.launcher = true,
            ("services", "") => self.services = true,
            ("programs", "") => self.programs = true,
            ("end", "") => self.end = true,
            ("restart", "") => self.restart = true,
            ("power", "") => self.power = true,
            ("network", "") => self.network = Network::Named,
            ("network", "www") => self.network = Network::NamedWithWww,
            ("network", "internet") => self.network = Network::Internet,
            ("network", "all") => self.network = Network::All,
            ("memory", "") => self.memory = Some(u64::MAX),
            ("memory", frames) => self.memory = Some(frames.parse().ok()?),
            ("directory", "") => self.directory = true,
            ("arguments", rules) => {
                Arguments::parse(rules)?;
            }
            ("directory", path) if path.starts_with('/') || path.starts_with("~/") => {
                let (path, only_read) = match path.strip_suffix(" read") {
                    Some(path) => (path.trim_end(), true),
                    None => (path, false),
                };
                let free = self.only.iter_mut().find(|only| only.is_none())?;
                *free = Some(Directory { path, only_read });
            }
            ("commands", names) if !names.is_empty() => self.commands = names,
            _ => return None,
        }
        Some(())
    }

    pub fn commands(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        self.commands.split_whitespace()
    }

    /// `arguments`, names and rules: which of the arguments of these commands are files.
    /// They get those and no others.
    fn arguments(&self) -> impl Iterator<Item = (&'a str, Arguments<'a>)> + use<'a> {
        let lines = self.text.lines().map(str::trim);
        lines.filter_map(|line| Arguments::parse(line.strip_prefix("arguments ")?))
    }

    /// Calls `f` with each file that a command needs because of its arguments, and what
    /// it does with that. The first argument is the command's name.
    pub fn files_in<'w>(&self, mut arguments: &[&'w str], f: impl FnMut(&'w str, Mode))
    where
        'a: 'w,
    {
        while let Some((name, rest)) = arguments.split_first() {
            let name = name.rsplit('/').next().unwrap_or(name);
            let mut all = self.arguments();
            let rules = all.find(|(names, rules)| rules.fits(names, name, rest));
            let Some((_, rules)) = rules else {
                return;
            };
            arguments = rest;
            if !rules.is_other_command() {
                return rules.files(arguments, f);
            }
        }
    }

    /// The paths of the lines that ask for one directory.
    pub fn only(&self) -> impl Iterator<Item = Directory<'a>> {
        self.only.into_iter().flatten()
    }
}
