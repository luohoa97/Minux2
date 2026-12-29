//! The shell: reads commands and runs them. The line editor and the commands
//! come from the shell of the first Minux.

#![no_std]
#![no_main]

mod editor;

use abi::{Error, kind, rights};
use editor::Editor;
use rt::{
    Notification, clock,
    display::Display,
    keyboard::Keyboard,
    line,
    loader::{Child, LoadError},
    names::{LookupError, look_up},
    object::{Status, copy, delete, make, make_region, reset, status, watch},
    service::{self, EXTRAS},
};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;

const SNAKE: &[u8] = include_bytes!(env!("PROGRAM_SNAKE"));
/// For the memory of one program, in frames.
const PROGRAM_FRAMES: u64 = 128;

const HELP: &str = "\
help          show this
echo TEXT     print the text
clear         clear the screen
status        show how long Minux has been running
snake         play Snake
snake NUMBER  the same, but the number decides where the food is
exit          end this shell
";

struct Shell {
    display: Display,
    keyboard: Keyboard,
    /// Where programs that the shell starts get their memory from.
    region: u64,
    ended: Notification,
}

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => error as u64,
    }
}

fn run() -> Result<(), Error> {
    let find = |role| {
        look_up(role).map_err(|error| match error {
            LookupError::NotFound => Error::BadArgument,
            LookupError::Ipc(error) => error,
        })
    };
    let shell = Shell {
        display: Display(find("display")?),
        keyboard: Keyboard(find("keyboard")?),
        region: make_region(MEMORY, PROGRAM_FRAMES)?,
        ended: Notification(make(MEMORY, kind::NOTIFICATION)?),
    };
    service::ready()?;
    shell.display.show_cursor(true)?;
    shell.display.clear()?;
    shell
        .display
        .print("Welcome to Minux. Type help for a list of commands.\n")?;
    let mut editor = Editor::new();
    loop {
        shell.display.print("sh> ")?;
        let line = editor.read_line(shell.display, shell.keyboard)?;
        if !shell.execute(line)? {
            return Ok(());
        }
    }
}

impl Shell {
    /// Returns whether to go on.
    fn execute(&self, line: &str) -> Result<bool, Error> {
        let line = line.trim();
        let (command, argument) = line.split_once(' ').unwrap_or((line, ""));
        let argument = argument.trim();
        match command {
            "" => {}
            "help" => self.display.print(HELP)?,
            "echo" => {
                self.display.print(argument)?;
                self.display.print("\n")?;
            }
            "clear" => self.display.clear()?,
            "status" => {
                let seconds = clock() / 1000;
                let (minutes, seconds) = (seconds / 60, seconds % 60);
                let text = line!("Minux has been running for {minutes} min {seconds} s\n");
                self.display.print(text.as_str())?;
            }
            "snake" if argument.is_empty() => self.run_program("snake", SNAKE, clock())?,
            "snake" => match argument.parse() {
                Ok(seed) => self.run_program("snake", SNAKE, seed)?,
                Err(_) => self.display.print("snake: that isn't a number\n")?,
            },
            "exit" => return Ok(false),
            _ => {
                self.display.print(command)?;
                self.display.print(": no such command. Try help\n")?;
            }
        }
        Ok(true)
    }

    /// Runs a program until it ends.
    fn run_program(&self, name: &str, file: &[u8], argument: u64) -> Result<(), Error> {
        let result = self.try_program(file, argument);
        // This ends the program too, if it still runs.
        reset(self.region)?;
        self.display.show_cursor(true)?;
        self.display.clear()?;
        let text = match result {
            Ok(Status::Exited(0)) => return Ok(()),
            Ok(how) => line!("{name}: {how:?}\n"),
            Err(error) => line!("{name}: can't start it: {error:?}\n"),
        };
        self.display.print(text.as_str())
    }

    fn try_program(&self, file: &[u8], argument: u64) -> Result<Status, LoadError> {
        let child = Child::load(SPACE, self.region, file)?;
        // What `rt::shell` expects, in this order.
        child.grant(self.display.0.0, rights::SEND, 0)?;
        child.grant(self.keyboard.0.0, rights::SEND, 0)?;
        let ended = copy(self.ended.0, rights::SEND, 1)?;
        watch(child.thread, ended)?;
        delete(ended)?;
        child.start(argument)?;
        delete(child.space)?;
        delete(child.capabilities)?;
        self.ended.wait()?;
        let how = status(child.thread)?;
        delete(child.thread)?;
        Ok(how)
    }
}
