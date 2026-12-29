//! The shell: reads commands and runs them. The line editor and the commands
//! come from the shell of the first Minux.
//!
//! It only reads and writes text. Whether its terminal is a window, the whole screen
//! or a serial port is up to init's service list, and the shell can't tell.
//!
//! It knows no programs. Those that init handed over are on its start page, each
//! with a file that says what the program needs.

#![no_std]
#![no_main]

mod directories;
mod editor;
mod programs;

use abi::{Error, access, kind};
use directories::Directories;
use editor::Editor;
use programs::Programs;
use rt::{
    Notification, clock,
    files::Failure,
    line,
    names::{LookupError, look_up},
    object::{self, make},
    service,
    services::{self, List, State},
    shell::{MEMORY, SERVICES, SPACE},
    start::{self, Environment, Unclear, Words, capability},
    terminal::Terminal,
};

rt::entry!(main);

const SYSTEM: &str = "Minux";
const MACHINE: &str = "x86_64";

/// Moves the cursor to the top left and clears everything.
const CLEAR: &str = "\x1b[H\x1b[2J";

const EXPORT_HELP: &str = "export: write it like NAME=VALUE\n";

const DEFAULT_PROMPT: &str = "sh> ";

const HELP: &str = "\
help               show this
echo TEXT          print the text
clear              clear the screen
cd [DIRECTORY]     go to a directory, or to your own
pwd                show which one that is
status             show how long Minux has been running
pstree             show what init is running
uname [-a]         show the name of the system, or also its version
env                show the environment variables
export NAME=VALUE  set one, for this shell and the programs it starts
unset NAME         remove one
exit               end this shell
$NAME in a command stands for the value, and ~ for your directory. Quotes keep
spaces: 'like this'. Ctrl-C ends a program.
Programs:";

struct Shell {
    terminal: Terminal,
    programs: Programs,
    environment: Environment,
    /// None if this shell has no files.
    directories: Option<Directories>,
    services: &'static List,
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run() -> Result<(), Error> {
    let find = |role| match look_up(role) {
        Ok(endpoint) => Ok(Some(endpoint)),
        Err(LookupError::NotFound) => Ok(None),
        Err(LookupError::Ipc(error)) => Err(error),
    };
    let space = capability(SPACE)?;
    let console = find("console")?.ok_or(Error::BadArgument)?;
    let events = make(capability(MEMORY)?, kind::NOTIFICATION)?;
    let terminal = Terminal::new(console, Notification(events))?;
    // Without windows, there is no such thing.
    let programs = Programs::new(events, find("compositor")?)?;
    // SAFETY: nothing else here uses that page, and it stays.
    let services = unsafe {
        object::map(
            space,
            capability(SERVICES)?,
            services::ADDRESS,
            access::READ,
        )?;
        List::at(services::ADDRESS)
    };
    let mut environment = Environment::new();
    for variable in start::page().environment() {
        if let Some((name, value)) = variable.to_str().ok().and_then(|v| v.split_once('=')) {
            // It came on a page, so it fits, except if someone sends too much.
            let _ = environment.set(name, value);
        }
    }
    let mut directories = Directories::open()?;
    if let Some(directories) = &mut directories {
        if let Some(home) = environment.get("HOME") {
            // Without it, this starts at the top.
            let _ = directories.make(home).and_then(|()| directories.go(home));
        }
        let _ = environment.set("PWD", directories.current());
    }
    service::ready()?;
    Shell {
        terminal,
        programs,
        environment,
        directories,
        services,
    }
    .run()
}

impl Shell {
    fn run(&mut self) -> Result<(), Error> {
        self.terminal.print(CLEAR)?;
        self.terminal
            .print("Welcome to Minux. Type help for a list of commands.\n")?;
        let mut editor = Editor::new();
        let mut room = [0; 1024];
        loop {
            let prompt = self.environment.get("PROMPT").unwrap_or(DEFAULT_PROMPT);
            let line = editor.read_line(&mut self.terminal, prompt)?;
            match Words::split(line, &self.environment, &mut room) {
                Ok(words) => {
                    if !self.execute(words)? {
                        break;
                    }
                }
                Err(Unclear::Quote) => self.terminal.print("There is a quote missing\n")?,
                Err(Unclear::TooLong) => self.terminal.print("That gets too long\n")?,
            }
        }
        self.terminal.end()
    }

    /// Returns whether to go on.
    fn execute(&mut self, words: Words) -> Result<bool, Error> {
        let mut arguments = words.iter();
        let Some(command) = arguments.next() else {
            return Ok(true);
        };
        match command {
            "help" => {
                self.terminal.print(HELP)?;
                self.programs.show_names(&mut self.terminal)?;
            }
            "echo" => {
                for (i, argument) in arguments.enumerate() {
                    self.terminal.print(if i > 0 { " " } else { "" })?;
                    self.terminal.print(argument)?;
                }
                self.terminal.print("\n")?;
            }
            "cd" => self.go(arguments.next())?,
            "pwd" => {
                let current = self.directories.as_ref().map_or("/", Directories::current);
                self.terminal.print(current)?;
                self.terminal.print("\n")?;
            }
            "clear" => self.terminal.print(CLEAR)?,
            "status" => {
                let seconds = clock() / 1000;
                let (minutes, seconds) = (seconds / 60, seconds % 60);
                let text = line!("Minux has been running for {minutes} min {seconds} s\n");
                self.terminal.print(text.as_str())?;
            }
            "pstree" => self.show_services()?,
            "uname" => {
                let version = abi::VERSION;
                let text = match arguments.next().unwrap_or("") {
                    "" | "-s" => line!("{SYSTEM}\n"),
                    "-r" => line!("{version}\n"),
                    "-m" => line!("{MACHINE}\n"),
                    "-a" => line!("{SYSTEM} {version} {MACHINE}\n"),
                    _ => line!("uname: it only knows -s, -r, -m and -a\n"),
                };
                self.terminal.print(text.as_str())?;
            }
            "env" => {
                for (name, value) in self.environment.iter() {
                    for part in [name, "=", value, "\n"] {
                        self.terminal.print(part)?;
                    }
                }
            }
            "export" => {
                let mut arguments = arguments.peekable();
                if arguments.peek().is_none() {
                    self.terminal.print(EXPORT_HELP)?;
                }
                for argument in arguments {
                    let problem = match argument.split_once('=') {
                        Some((name, value)) if Environment::is_name(name) => {
                            let result = self.environment.set(name, value);
                            result.err().map(|_| "export: there is no room for that\n")
                        }
                        _ => Some(EXPORT_HELP),
                    };
                    if let Some(problem) = problem {
                        self.terminal.print(problem)?;
                    }
                }
            }
            "unset" => arguments.for_each(|name| self.environment.remove(name)),
            "exit" => return Ok(false),
            _ => {
                let directories = self.directories.as_mut();
                self.programs
                    .run(&mut self.terminal, words, &self.environment, directories)?;
            }
        }
        Ok(true)
    }

    /// Without a path, that's the user's own directory.
    fn go(&mut self, path: Option<&str>) -> Result<(), Error> {
        let Some(directories) = &mut self.directories else {
            return self.terminal.print("cd: there are no files here\n");
        };
        let path = path.or(self.environment.get("HOME")).unwrap_or("/");
        let problem = match directories.go(path) {
            Ok(()) => {
                let result = self.environment.set("PWD", directories.current());
                return match result {
                    Ok(()) => Ok(()),
                    Err(_) => self.terminal.print("cd: there is no room for PWD\n"),
                };
            }
            Err(Failure::NotFound) => "no such directory",
            Err(Failure::NotDirectory) => "not a directory",
            Err(Failure::NameTooLong) => "that's too long",
            Err(Failure::Unreachable) => return Err(Error::Disconnected),
            Err(_) => "that didn't work",
        };
        for part in ["cd: ", path, ": ", problem, "\n"] {
            self.terminal.print(part)?;
        }
        Ok(())
    }

    /// This shell waits while a program runs, so there is never one to show here.
    fn show_services(&mut self) -> Result<(), Error> {
        self.terminal.print("init\n")?;
        let mut all = self.services.iter().peekable();
        while let Some((name, state, restarts)) = all.next() {
            let branch = if all.peek().is_some() { "|-" } else { "`-" };
            self.terminal.print(line!("{branch}{name}").as_str())?;
            let state = match state {
                State::Ready => "",
                State::Waiting => ", waiting for others",
                State::Starting => ", starting",
                State::Stopped => ", stopped",
            };
            self.terminal.print(state)?;
            if restarts > 0 {
                self.terminal
                    .print(line!(", restarted {restarts}x").as_str())?;
            }
            self.terminal.print("\n")?;
        }
        Ok(())
    }
}
