//! Files 0, 1 and 2 of programs that have a terminal. Programs read whole lines, and
//! this lets people edit them, as Linux does by itself.

use crate::{
    Local,
    files::Failure,
    posix::{EINVAL, set_errno, set_output},
};
use abi::Error;
use alloc::vec::Vec;
use core::ffi::c_void;
use rt::{Endpoint, Notification, keyboard::Key, terminal::Terminal};

struct Lines {
    terminal: Terminal,
    /// The last line, with its end.
    line: Vec<u8>,
    /// How much of it the program has read.
    next: usize,
}

static LINES: Local<Option<Lines>> = Local::new(None);

/// Has the three files that every program starts with lead to a terminal. The
/// notification must have all rights and no badge. Call this after [`crate::init`].
pub fn use_terminal(console: Endpoint, events: Notification) -> Result<(), Error> {
    let terminal = Terminal::new(console, events)?;
    let lines = Lines {
        terminal,
        line: Vec::new(),
        next: 0,
    };
    LINES.with(|all| *all = Some(lines));
    set_output(|text| {
        LINES.with(|lines| {
            if let Some(lines) = lines {
                // It's only gone when the shell is, and that ends this program too.
                let _ = lines.terminal.write(text);
            }
        });
    });
    Ok(())
}

pub fn is_there() -> bool {
    LINES.with(|lines| lines.is_some())
}

/// Returns 0 at the end of the input. More can follow, if the program asks again.
pub fn read(to: &mut [u8]) -> Result<usize, Failure> {
    LINES.with(|lines| {
        let Some(lines) = lines else { return Ok(0) };
        if lines.next == lines.line.len() {
            lines.read_line().map_err(|_| Failure::Broken)?;
        }
        let rest = &lines.line[lines.next..];
        let count = rest.len().min(to.len());
        to[..count].copy_from_slice(&rest[..count]);
        lines.next += count;
        Ok(count)
    })
}

impl Lines {
    fn read_line(&mut self) -> Result<(), Error> {
        const KILL: Key = Key::control(b'u');
        const END: Key = Key::control(b'd');
        self.line.clear();
        self.next = 0;
        loop {
            match self.terminal.read()? {
                Key::ENTER => {
                    self.line.push(b'\n');
                    return self.terminal.print("\n");
                }
                // The line goes to the program as it is. If it's empty, that means
                // that there is no more.
                END => return Ok(()),
                Key::BACKSPACE => {
                    if self.line.pop().is_some() {
                        self.terminal.print("\x08 \x08")?;
                    }
                }
                KILL => {
                    for _ in self.line.drain(..) {
                        self.terminal.print("\x08 \x08")?;
                    }
                }
                // Looks like a space, so that everything takes up one column.
                Key::TAB => {
                    self.line.push(b'\t');
                    self.terminal.print(" ")?;
                }
                key => {
                    if let Some(byte) = key.character() {
                        self.line.push(byte);
                        self.terminal.write(&[byte])?;
                    }
                }
            }
        }
    }
}

const TIOCGWINSZ: u64 = 0x5413;

/// `struct winsize`. The size in pixels is unknown.
#[repr(C)]
struct Size {
    rows: u16,
    columns: u16,
    pixels: [u16; 2],
}

/// Only knows how to ask for a terminal's size.
///
/// # Safety
/// `argument` must be valid for what the request writes.
pub unsafe fn control(request: u64, argument: *mut c_void) -> i32 {
    let size = LINES.with(|lines| lines.as_ref().map(|lines| lines.terminal.size()));
    match size {
        Some(Ok((columns, rows))) if request == TIOCGWINSZ => {
            let limit = |count: usize| count.try_into().unwrap_or(u16::MAX);
            let size = Size {
                rows: limit(rows),
                columns: limit(columns),
                pixels: [0; 2],
            };
            // SAFETY: the caller guarantees it.
            unsafe { argument.cast::<Size>().write(size) };
            0
        }
        Some(_) => set_errno(EINVAL),
        None => set_errno(Failure::NotTerminal as i32),
    }
}
