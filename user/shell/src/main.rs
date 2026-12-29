//! The shell: reads commands and runs them. The line editor and the commands
//! come from the shell of the first Minux.
//!
//! The argument says where it runs. With 0 it has the whole screen, and lends it
//! to one program at a time. With 1 it has a window, and so has each program.

#![no_std]
#![no_main]

mod editor;
mod programs;

use abi::Error;
use editor::Editor;
use programs::Programs;
use rt::{
    clock,
    display::Display,
    keyboard::Keyboard,
    line,
    names::{LookupError, look_up},
    service::{self, EXTRAS},
};
use window::{Options, Terminal};

rt::entry!(main);

/// What init's service list grants.
const SPACE: u64 = EXTRAS;
const MEMORY: u64 = EXTRAS + 1;

const SNAKE: &[u8] = include_bytes!(env!("PROGRAM_SNAKE"));
const HANG: &[u8] = include_bytes!(env!("PROGRAM_HANG"));

/// Of the window: 80 columns and 30 rows.
const WINDOW_SIZE: (u32, u32) = (640, 480);

const HELP: &str = "\
help          show this
echo TEXT     print the text
clear         clear the screen
status        show how long Minux has been running
snake         play Snake
snake NUMBER  the same, but the number decides where the food is
";
const WINDOW_HELP: &str = "\
programs      list the programs that this shell started
stop NUMBER   end one of them, even if it hangs
hang          start a program that hangs, to try that
";
const HELP_END: &str = "exit          end this shell\n";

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
    let (mut terminal, mut programs) = if in_window {
        let compositor = find("compositor")?;
        let options = Options {
            compositor,
            space: SPACE,
            memory: MEMORY,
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
    service::ready()?;
    terminal.show_cursor(true)?;
    terminal.clear()?;
    terminal.print("Welcome to Minux. Type help for a list of commands.\n")?;
    let mut editor = Editor::new();
    loop {
        programs.report(&mut terminal)?;
        terminal.print("sh> ")?;
        let line = editor.read_line(&mut terminal, |terminal| programs.clean_up(terminal))?;
        let Some(line) = line else { break };
        if !execute(&mut terminal, &mut programs, line)? {
            break;
        }
    }
    terminal.close()
}

/// Returns whether to go on.
fn execute(terminal: &mut Terminal, programs: &mut Programs, line: &str) -> Result<bool, Error> {
    let line = line.trim();
    let (command, argument) = line.split_once(' ').unwrap_or((line, ""));
    let argument = argument.trim();
    match command {
        "" => {}
        "help" => {
            terminal.print(HELP)?;
            if programs.have_windows() {
                terminal.print(WINDOW_HELP)?;
            }
            terminal.print(HELP_END)?;
        }
        "echo" => {
            terminal.print(argument)?;
            terminal.print("\n")?;
        }
        "clear" => terminal.clear()?,
        "status" => {
            let seconds = clock() / 1000;
            let (minutes, seconds) = (seconds / 60, seconds % 60);
            let text = line!("Minux has been running for {minutes} min {seconds} s\n");
            terminal.print(text.as_str())?;
        }
        "snake" if argument.is_empty() => programs.run(terminal, "snake", SNAKE, clock())?,
        "snake" => match argument.parse() {
            Ok(seed) => programs.run(terminal, "snake", SNAKE, seed)?,
            Err(_) => terminal.print("snake: that isn't a number\n")?,
        },
        "hang" if programs.have_windows() => {
            programs.run(terminal, "hang", HANG, 0)?;
        }
        "programs" if programs.have_windows() => programs.list(terminal)?,
        "stop" if programs.have_windows() => {
            let stopped = match argument.parse() {
                Ok(number) => programs.stop(number)?,
                Err(_) => false,
            };
            if !stopped {
                terminal.print("stop: no such program. Try programs\n")?;
            }
        }
        "exit" => return Ok(false),
        _ => {
            terminal.print(command)?;
            terminal.print(": no such command. Try help\n")?;
        }
    }
    Ok(true)
}
