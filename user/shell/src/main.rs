//! The shell: reads commands and runs them. The line editor and the commands
//! come from the shell of the first Minux.
//!
//! The argument says where it runs. With 0 it has the whole screen, and lends it
//! to one program at a time. With 1 it has a window, and so can each program.
//!
//! It knows no programs. Those that init handed over are on its start page, each
//! with a file that says what the program needs.

#![no_std]
#![no_main]

mod editor;
mod programs;

use abi::{Error, access};
use editor::Editor;
use programs::{Outcome, Programs};
use rt::{
    clock,
    display::Display,
    keyboard::Keyboard,
    line,
    names::{LookupError, look_up},
    object, service,
    services::{self, List, State},
    shell::{MEMORY, SERVICES, SPACE},
    start::{self, Environment, capability},
};
use window::{Options, Terminal};

rt::entry!(main);

/// Of the window: 80 columns and 30 rows.
const WINDOW_SIZE: (u32, u32) = (640, 480);

const SYSTEM: &str = "Minux";
const MACHINE: &str = "x86_64";

const DEFAULT_PROMPT: &str = "sh> ";

const HELP: &str = "\
help               show this
echo TEXT          print the text
clear              clear the screen
status             show how long Minux has been running
pstree             show what init is running
uname [-a]         show the name of the system, or also its version
env                show the environment variables
export NAME=VALUE  set one, for this shell and the programs it starts
unset NAME         remove one
exit               end this shell
$NAME in a command stands for the value. Ctrl-C ends a program.
Programs:";

struct Shell {
    terminal: Terminal,
    programs: Programs,
    environment: Environment,
    services: &'static List,
}

fn main(argument: usize) -> u64 {
    match run(argument != 0) {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run(in_window: bool) -> Result<(), Error> {
    let find = |role| {
        look_up(role).map_err(|error| match error {
            LookupError::NotFound => Error::BadArgument,
            LookupError::Ipc(error) => error,
        })
    };
    let space = capability(SPACE)?;
    let (terminal, programs) = if in_window {
        let compositor = find("compositor")?;
        let options = Options {
            compositor,
            space,
            memory: capability(MEMORY)?,
            title: "Shell",
            size: WINDOW_SIZE,
        };
        // SAFETY: this is the only one.
        let terminal = unsafe { Terminal::open(options) }?;
        let programs = Programs::in_windows(&terminal, compositor)?;
        (terminal, programs)
    } else {
        let display = Display(find("display")?);
        let keyboard = Keyboard(find("keyboard")?);
        let programs = Programs::on_screen(display, keyboard)?;
        (Terminal::Screen { display, keyboard }, programs)
    };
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
    service::ready()?;
    Shell {
        terminal,
        programs,
        environment,
        services,
    }
    .run()
}

impl Shell {
    fn run(&mut self) -> Result<(), Error> {
        self.terminal.show_cursor(true)?;
        self.terminal.clear()?;
        self.terminal
            .print("Welcome to Minux. Type help for a list of commands.\n")?;
        let mut editor = Editor::new();
        let mut room = [0; 1024];
        loop {
            let prompt = self.environment.get("PROMPT").unwrap_or(DEFAULT_PROMPT);
            self.terminal.print(prompt)?;
            let Some(line) = editor.read_line(&mut self.terminal)? else {
                break;
            };
            let Ok(line) = self.environment.expand(line, &mut room) else {
                self.terminal.print("That gets too long\n")?;
                continue;
            };
            if !self.execute(line)? {
                break;
            }
        }
        self.terminal.close()
    }

    /// Returns whether to go on.
    fn execute(&mut self, line: &str) -> Result<bool, Error> {
        let line = line.trim();
        let (command, argument) = line.split_once(' ').unwrap_or((line, ""));
        let argument = argument.trim();
        match command {
            "" => {}
            "help" => {
                self.terminal.print(HELP)?;
                for name in programs::names() {
                    self.terminal.print(" ")?;
                    self.terminal.print(name)?;
                }
                self.terminal.print("\n")?;
            }
            "echo" => {
                self.terminal.print(argument)?;
                self.terminal.print("\n")?;
            }
            "clear" => self.terminal.clear()?,
            "status" => {
                let seconds = clock() / 1000;
                let (minutes, seconds) = (seconds / 60, seconds % 60);
                let text = line!("Minux has been running for {minutes} min {seconds} s\n");
                self.terminal.print(text.as_str())?;
            }
            "pstree" => self.show_services()?,
            "uname" => {
                let version = abi::VERSION;
                let text = match argument {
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
                let problem = match argument.split_once('=') {
                    Some((name, value)) if Environment::is_name(name) => {
                        let result = self.environment.set(name, value);
                        result.err().map(|_| "export: there is no room for that\n")
                    }
                    _ => Some("export: write it like NAME=VALUE\n"),
                };
                if let Some(problem) = problem {
                    self.terminal.print(problem)?;
                }
            }
            "unset" => self.environment.remove(argument),
            "exit" => return Ok(false),
            name => {
                let outcome =
                    self.programs
                        .run(&mut self.terminal, name, argument, &self.environment)?;
                return Ok(outcome != Outcome::Closed);
            }
        }
        Ok(true)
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
