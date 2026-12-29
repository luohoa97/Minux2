//! Starts programs for panels and menus, as often as someone asks. So programs need no place in
//! init's service list, and whoever has a button for one doesn't need its rights.
//!
//! Init hands this program what programs may need, as it does for a shell. A program gets the part
//! that its file of needs in `/usr/share/needs` asks for. Those who ask can only say a
//! name, and hand over one file of theirs for the program: no other arguments, and no program
//! without a window. If it's a terminal, the shell comes
//! with it, and that gets the directories, the internet and so on that this program holds.
//!
//! All programs end with the launcher, and that ends with the compositor.

#![no_std]
#![no_main]

extern crate alloc;

mod defaults;

use abi::Error;
use alloc::{string::String, vec::Vec};
use core::ffi::c_char;
use minux_libc::{files::keep_none, internet::use_network, processes};
use rt::{
    Endpoint, Event, Log, Message,
    launcher::{Answer, Asked, MAX_FILE_NAME, Request},
    names::look_up,
    object::delete,
    reply,
    service::{self, CALLS, EXTRAS},
    shell::{ENDPOINT, MEMORY, NETWORK, SPACE},
    start::capability,
};

rt::entry!(main);

unsafe extern "C" {
    fn getenv(name: *const c_char) -> *const c_char;
    fn mkdir(path: *const c_char, mode: u32) -> i32;
}

/// What init's service list grants first. It finds the rest by name.
const LOG: Log = Log(EXTRAS);

fn main(_: usize) -> u64 {
    match run() {
        Ok(()) => 0,
        Err(error) => {
            let _ = LOG.line(format_args!("launcher: can't go on: {error:?}"));
            1
        }
    }
}

fn run() -> Result<(), Error> {
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(capability(SPACE)?, capability(MEMORY)?, |_| {}) }?;
    let compositor = look_up("compositor").map_err(|_| Error::BadArgument)?;
    processes::share_compositor(compositor);
    // For those that show others, such as the settings.
    processes::share_launcher(Endpoint(capability(ENDPOINT)?));
    keep_none();
    if let Ok(grant) = capability(NETWORK) {
        use_network(Endpoint(grant));
    }
    // SAFETY: both are C strings. A program can't save anything without this directory, but
    // it can say that best itself.
    unsafe {
        let home = getenv(c"HOME".as_ptr());
        if !home.is_null() {
            mkdir(home, 0o755);
        }
    }
    let ended = processes::ended()?;
    let mut waiting = Waiting::default();
    service::ready()?;
    loop {
        match CALLS.recv_or_wait(true, ended, None)? {
            Event::Call(request) => {
                let (answer, number) = waiting.handle(request.message, request.capability);
                // Someone who is gone by now needs no answer.
                let _ = reply(Message {
                    label: answer as u64,
                    words: [number.into(), 0, 0, 0],
                });
            }
            _ => processes::forget_ended(|name, how| {
                let _ = match how {
                    0 => LOG.line(format_args!("launcher: {name} ended")),
                    _ => LOG.line(format_args!("launcher: {name} ended with {how:#x}")),
                };
            }),
        }
    }
}

/// A file that waits for the rest of its name.
struct Given {
    number: u32,
    program: Asked,
    grant: u64,
    name: Vec<u8>,
}

impl Drop for Given {
    fn drop(&mut self) {
        let _ = delete(self.grant);
    }
}

#[derive(Default)]
struct Waiting {
    files: Vec<Given>,
    last: u32,
}

impl Waiting {
    /// More than this only comes from someone who never says the names.
    const MOST: usize = 8;

    /// Returns the answer, and the number of a file whose name comes next.
    fn handle(&mut self, message: Message, came: Option<u64>) -> (Answer, u32) {
        let request = Request::new(message);
        if let (Some(Request::OpenFile(program)), Some(grant)) = (request, came) {
            if self.files.len() == Self::MOST {
                self.files.remove(0);
            }
            self.last = self.last.wrapping_add(1);
            self.files.push(Given {
                number: self.last,
                program,
                grant,
                name: Vec::new(),
            });
            return (Answer::Started, self.last);
        }
        if let Some(handle) = came {
            let _ = delete(handle);
        }
        let answer = match Request::new(message) {
            Some(Request::Open(program)) => open(&program, None),
            Some(Request::Name { number, text }) => self.name(number, &text),
            _ => Answer::Unknown,
        };
        (answer, 0)
    }

    fn name(&mut self, number: u32, text: &[u8]) -> Answer {
        let Some(place) = self.files.iter().position(|file| file.number == number) else {
            return Answer::Failed;
        };
        let end = text.iter().position(|byte| *byte == 0);
        let file = &mut self.files[place];
        file.name.extend(&text[..end.unwrap_or(text.len())]);
        if end.is_none() && file.name.len() <= MAX_FILE_NAME {
            return Answer::Started;
        }
        let file = self.files.remove(place);
        let name = str::from_utf8(&file.name).unwrap_or("");
        if matches!(name, "" | "." | "..") || name.contains('/') || name.len() > MAX_FILE_NAME {
            return Answer::Failed;
        }
        open(&file.program, Some((name, Endpoint(file.grant))))
    }
}

fn open(asked: &Asked, file: Option<(&str, Endpoint)>) -> Answer {
    let Some(name) = asked.name() else {
        return Answer::Unknown;
    };
    let browser = defaults::program_for("x-scheme-handler/http");
    let more: Vec<String> = browser
        .map(|name| ["BROWSER=", &name].concat())
        .into_iter()
        .collect();
    match processes::start_program(name, &more, file) {
        Ok(()) => {
            let _ = LOG.line(format_args!("launcher: started {name}"));
            Answer::Started
        }
        Err(processes::NotStarted::Unknown) => {
            let _ = LOG.line(format_args!("launcher: there is no program {name}"));
            Answer::Unknown
        }
        Err(processes::NotStarted::TakesNoFile) => {
            let _ = LOG.line(format_args!("launcher: {name} doesn't open files"));
            Answer::TakesNoFile
        }
        Err(processes::NotStarted::Failed(error)) => {
            let _ = LOG.line(format_args!("launcher: {name} can't start: error {error}"));
            Answer::Failed
        }
    }
}
