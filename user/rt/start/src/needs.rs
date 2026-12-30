//! What a program needs, from the small text file beside it. The program that
//! starts it decides whether it gets that.

use crate::{Arguments, Mode};
use core::fmt;

pub const MAX_DIRECTORIES: usize = 12;

/// Something that a program can't have unless the user says so, if it didn't come with the
/// system. It's written like the line that asks for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want<'a> {
    /// Never [`Network::Nothing`] or [`Network::All`].
    Network(Network),
    /// One of the user's own directories, by its path in there. An empty one is all of the
    /// user's files, but nothing private, like settings and what programs keep for
    /// themselves. If it only wants to read, a yes gives it no more than that.
    Directory { path: &'a str, only_read: bool },
    /// The 3D commands of the graphics card.
    Gpu,
}

impl fmt::Display for Want<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(Network::Internet) => f.write_str("network internet"),
            Self::Network(Network::NamedWithWww) => f.write_str("network www"),
            Self::Network(_) => f.write_str("network"),
            Self::Directory { path, only_read } => {
                let slash = if path.is_empty() { "" } else { "/" };
                let read = if *only_read { " read" } else { "" };
                write!(f, "directory ~{slash}{path}{read}")
            }
            Self::Gpu => f.write_str("gpu"),
        }
    }
}

/// How long the path of a directory can be that a downloaded program asks for. People have
/// to be able to read all of it.
const MAX_WANTED: usize = 48;

/// Whether a downloaded program can ask for this directory of the user's.
fn can_want(path: &str) -> bool {
    // Hidden ones have settings, and some of those say which programs run. The other is
    // where programs like this one keep what is only for them.
    let is_name = |name: &str| !name.is_empty() && !name.starts_with('.');
    let is_plain = |c: char| c.is_alphanumeric() || " /-_.,+()&".contains(c);
    path.len() <= MAX_WANTED
        && path.chars().all(is_plain)
        && path.split('/').all(is_name)
        && path.split('/').next() != Some("Programs")
        && !path.contains("  ")
        && !path.split('/').any(|name| name.trim() != name)
}

/// What every program can read, because it's the same for everyone with this system. A
/// window can't show text without the fonts.
const FOR_ALL: &[&str] = &["/usr/share", "/etc/fonts", "/etc/certificates"];

fn is_for_all(path: &str) -> bool {
    let is_inside = |place: &str| {
        let rest = path.strip_prefix(place);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    FOR_ALL.iter().any(|place| is_inside(place)) && !path.split('/').any(|name| name == "..")
}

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
    /// `processes`: what a private `/proc` shows, which is only the programs that whoever starts
    /// it has started and that still run, that one, and itself. It sees what they were started
    /// with and how much time and memory they take, and can't do anything to them.
    pub processes: bool,
    /// `processes end`: the same, and it can end those that it sees, except the one that starts
    /// it.
    pub ends_processes: bool,
    /// `end`: ending those programs whose numbers are in its arguments, if whoever starts
    /// it has started them. It can't reach any other.
    pub end: bool,
    /// `restart`: restarting services.
    pub restart: bool,
    /// `stop`: stopping services, and starting them again.
    pub stop: bool,
    /// `power`: turning the computer off.
    pub power: bool,
    /// `accounts`: adding users, changing the user's password and logging out. The service for
    /// that decides what this user may do.
    pub accounts: bool,
    /// `system`: asking for another version of the system, which only comes if it's signed.
    pub system: bool,
    /// `hatpaks`: asking for programs for everyone. The service for that decides whether this user
    /// may.
    pub hatpaks: bool,
    /// `log-out`: only logging out, and nothing else of `accounts`.
    pub log_out: bool,
    /// `permissions`: seeing what the user let downloaded programs do, and forgetting it.
    pub permissions: bool,
    /// `confirm`: asking the user, in front of everything else, whether they want one dangerous
    /// thing to happen. The service that does it insists on their yes.
    pub confirm: bool,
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
    /// `picker paths`: the same as `picker`. Also, when the program opens a file of the user's
    /// that it doesn't have, the C library asks the user for that one. That's for programs
    /// where people type paths.
    pub picker_for_paths: bool,
    /// `launcher`: a way to start programs that have a window, by their names. Each gets what
    /// its own needs say, and nothing from the one who asked.
    pub launcher: bool,
    /// `terminal`: it's the terminal of a shell. Whoever starts it also starts the shell that
    /// `SHELL` names, and they end together.
    pub terminal: bool,
    /// `shell`: what whoever starts it has of directories, windows, the internet, sound and so
    /// on, to hand it on to the commands that people type.
    pub shell: bool,
    /// `bus own NAME` and `bus talk NAME`: names that it may have on the desktop's bus, for
    /// D-Bus, and those that it may talk to. At
    /// the end, `.*` stands for all that start like this, and `*` alone for all. See [`Self::names_on_bus`].
    pub bus: bool,
    /// `directory`: the current directory of whoever starts it, and what is in it.
    pub directory: bool,
    /// The whole text, for the lines that there can be many of.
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
            processes: false,
            ends_processes: false,
            end: false,
            restart: false,
            stop: false,
            power: false,
            accounts: false,
            system: false,
            hatpaks: false,
            log_out: false,
            permissions: false,
            confirm: false,
            memory: None,
            network: Network::Nothing,
            sound: false,
            gpu: false,
            picker: false,
            picker_only_reads: false,
            picker_for_paths: false,
            launcher: false,
            terminal: false,
            shell: false,
            bus: false,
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
            ("picker", "paths") => {
                self.picker = true;
                self.picker_for_paths = true;
            }
            ("launcher", "") => self.launcher = true,
            ("terminal", "") => self.terminal = true,
            ("shell", "") => self.shell = true,
            ("services", "") => self.services = true,
            ("programs", "") => self.programs = true,
            ("processes", "") => self.processes = true,
            ("processes", "end") => {
                self.processes = true;
                self.ends_processes = true;
            }
            ("end", "") => self.end = true,
            ("restart", "") => self.restart = true,
            ("stop", "") => self.stop = true,
            ("power", "") => self.power = true,
            ("accounts", "") => self.accounts = true,
            ("system", "") => self.system = true,
            ("hatpaks", "") => self.hatpaks = true,
            ("log-out", "") => self.log_out = true,
            ("permissions", "") => self.permissions = true,
            ("confirm", "") => self.confirm = true,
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
            ("directory", line) => {
                let (path, only_read) = match line.strip_suffix(" read") {
                    Some(path) => (path.trim_end(), true),
                    None => (line, false),
                };
                if !path.starts_with('/') && !path.starts_with("~/") && path != "~" {
                    return None;
                }
                let free = self.only.iter_mut().find(|only| only.is_none())?;
                *free = Some(Directory { path, only_read });
            }
            // `text` keeps them.
            ("file", path) => {
                let is_name = |name: &str| !matches!(name, "" | "." | "..");
                if !path.strip_prefix("~/")?.split('/').all(is_name) {
                    return None;
                }
            }
            ("bus", rule) => {
                let (what, name) = rule.split_once(' ')?;
                if !matches!(what, "own" | "talk" | "hear")
                    || !(name.contains('.') || name == "*")
                    || name.contains(' ')
                {
                    return None;
                }
                self.bus = true;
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

    /// What is left of these needs for a program that didn't come with the system. Whoever
    /// made it wrote them, so they are only a question. What nobody gets to say yes to is
    /// gone: the services, the users, starting other programs, private networks, files in its arguments, and directories that are neither the user's own nor
    /// [the same for everyone](FOR_ALL).
    ///
    /// It can have a terminal, windows, sound, some memory and the file picker without
    /// asking, and [`Self::wants`] says what takes a yes.
    pub fn for_download(self) -> Self {
        let mut only = [None; MAX_DIRECTORIES];
        let mut places = only.iter_mut();
        for only in self.only() {
            let path = only.path;
            let wanted = path == "~" || path.strip_prefix("~/").is_some_and(can_want);
            if (wanted || is_for_all(path))
                && let Some(place) = places.next()
            {
                *place = Some(only);
            }
        }
        Self {
            program: None,
            window: self.window,
            console: true,
            services: false,
            programs: false,
            processes: false,
            ends_processes: false,
            end: false,
            restart: false,
            stop: false,
            power: false,
            accounts: false,
            system: false,
            hatpaks: false,
            log_out: false,
            permissions: false,
            confirm: false,
            memory: Some(u64::MAX),
            network: match self.network {
                Network::All => Network::Nothing,
                network => network,
            },
            sound: self.sound,
            picker: self.picker,
            picker_only_reads: self.picker_only_reads,
            picker_for_paths: self.picker_for_paths,
            launcher: false,
            gpu: self.gpu,
            // A shell gets much more than its needs say.
            terminal: false,
            shell: false,
            bus: false,
            directory: false,
            text: "",
            only,
            commands: "",
        }
    }

    /// What the user has to agree to, after [`Self::for_download`].
    pub fn wants(&self) -> impl Iterator<Item = Want<'a>> {
        let network = (self.network != Network::Nothing).then_some(Want::Network(self.network));
        let directories = self.only().filter_map(|Directory { path, only_read }| {
            let path = match path {
                "~" => "",
                path => path.strip_prefix("~/")?,
            };
            Some(Want::Directory { path, only_read })
        });
        let gpu = self.gpu.then_some(Want::Gpu);
        let first = network.into_iter().chain(gpu);
        first.chain(directories)
    }

    /// The same without [`Self::wants`], for when the user doesn't agree.
    pub fn without_wants(self) -> Self {
        Self {
            network: Network::Nothing,
            gpu: false,
            only: self
                .only
                .map(|only| only.filter(|only| !only.path.starts_with('~'))),
            ..self
        }
    }

    /// What it may do on the bus, such as `own org.example.Name`.
    pub fn names_on_bus(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        let lines = self.text.lines().map(str::trim);
        lines.filter_map(|line| line.strip_prefix("bus "))
    }

    /// `file` and a path that starts with `~/`: that one file of the user's, to read and
    /// write. It's made if it's missing. These are the paths without the start.
    pub fn files(&self) -> impl Iterator<Item = &'a str> + use<'a> {
        let lines = self.text.lines().map(str::trim);
        lines.filter_map(|line| line.strip_prefix("file ~/"))
    }

    /// The paths of the lines that ask for one directory.
    pub fn only(&self) -> impl Iterator<Item = Directory<'a>> {
        self.only.into_iter().flatten()
    }
}
