//! The programs that the shell starts, one at a time.

use abi::{Error, kind, rights};
use rt::{
    Endpoint, Notification,
    display::Display,
    keyboard::{Key, Keyboard},
    line,
    loader::{Child, LoadError, map_whole_file},
    object::{Status, copy, delete, make, make_region, reset, status, watch},
    shell::{COMPOSITOR, DISPLAY, KEYBOARD, MEMORY, NEEDS, PROGRAM_MEMORY, SPACE},
    start::{self, Builder, Environment, Full, Needs, Page, capability},
};
use window::Terminal;

/// Where program files go, and how much room there is for each. Nothing else here
/// uses addresses like that.
const FILES_START: u64 = 0x40_0000_0000;
const FILE_ROOM: u64 = 1 << 26;
/// The handles of files must be below this.
const MAX_HANDLES: usize = 64;

/// Set when the program ended. The first bit is the window's.
const ENDED: u64 = 2;

/// Where programs draw.
#[derive(Clone, Copy)]
enum Mode {
    Screen(Display, Keyboard),
    Windows(Endpoint),
}

#[derive(PartialEq, Eq)]
pub enum Outcome {
    Ended,
    /// Someone closed the shell's window meanwhile.
    Closed,
}

pub struct Programs {
    mode: Mode,
    space: u64,
    memory: u64,
    /// Each program gets everything from this, and gives it back at the end.
    region: u64,
    /// Gets [`ENDED`].
    events: Notification,
    /// The files that are mapped, by handle.
    files: [Option<&'static [u8]>; MAX_HANDLES],
}

/// All programs that this shell can start.
pub fn names() -> impl Iterator<Item = &'static str> {
    let all = start::page().capabilities();
    all.filter_map(|(name, _)| Page::file_name(name)?.strip_suffix(NEEDS))
}

impl Programs {
    pub fn on_screen(display: Display, keyboard: Keyboard) -> Result<Self, Error> {
        let events = make(capability(MEMORY)?, kind::NOTIFICATION)?;
        Self::new(Mode::Screen(display, keyboard), Notification(events))
    }

    pub fn in_windows(terminal: &Terminal, compositor: Endpoint) -> Result<Self, Error> {
        let events = terminal.notification().ok_or(Error::BadArgument)?;
        Self::new(Mode::Windows(compositor), events)
    }

    fn new(mode: Mode, events: Notification) -> Result<Self, Error> {
        Ok(Self {
            mode,
            space: capability(SPACE)?,
            memory: capability(MEMORY)?,
            region: capability(PROGRAM_MEMORY)?,
            events,
            files: [None; MAX_HANDLES],
        })
    }

    /// Maps a file, unless it is already.
    fn open(&mut self, handle: u64) -> Result<&'static [u8], Error> {
        let file = self.files.get_mut(handle as usize);
        let file = file.ok_or(Error::TableFull)?;
        if let Some(file) = file {
            return Ok(file);
        }
        let start = FILES_START + handle * FILE_ROOM;
        // SAFETY: each handle has its own addresses, and comes here once.
        let new = unsafe { map_whole_file(handle, self.space, self.memory, start) }?;
        *file = Some(new);
        Ok(new)
    }

    /// Runs a program until it ends, or until someone presses control and C here.
    pub fn run(
        &mut self,
        terminal: &mut Terminal,
        name: &str,
        arguments: &str,
        environment: &Environment,
    ) -> Result<Outcome, Error> {
        let mut say = |text: &str| {
            terminal.print(name)?;
            terminal.print(text)?;
            Ok(Outcome::Ended)
        };
        let needs = start::file(line!("{name}{NEEDS}").as_str());
        let (Ok(file), Ok(needs)) = (start::file(name), needs) else {
            return say(": no such command. Try help\n");
        };
        let needs = str::from_utf8(self.open(needs)?).unwrap_or("?");
        let needs = match Needs::parse(needs) {
            Ok(needs) => needs,
            Err(line) => return say(line!("{NEEDS}: line {line} makes no sense\n").as_str()),
        };
        let takes_screen = match self.mode {
            Mode::Screen(..) if needs.screen => true,
            Mode::Screen(..) if needs.window => return say(" needs windows\n"),
            _ => false,
        };
        let file = self.open(file)?;
        let thread = match self.start(file, &needs, name, arguments, environment) {
            Ok(thread) => thread,
            Err(error) => {
                reset(self.region)?;
                return match error {
                    LoadError::Kernel(Error::OutOfMemory) => say(": not enough memory\n"),
                    error => say(line!(": can't start it: {error:?}\n").as_str()),
                };
            }
        };
        let outcome = self.wait(terminal, thread)?;
        let how = status(thread)?;
        delete(thread)?;
        // This ends the program too, if it still runs.
        reset(self.region)?;
        if takes_screen {
            terminal.show_cursor(true)?;
            terminal.clear()?;
        }
        if !matches!(how, Status::Running | Status::Exited(0)) {
            terminal.print(line!("{name}: {how:?}\n").as_str())?;
        }
        Ok(outcome)
    }

    fn wait(&self, terminal: &mut Terminal, thread: u64) -> Result<Outcome, Error> {
        loop {
            match self.mode {
                Mode::Screen(..) => {
                    self.events.wait()?;
                }
                Mode::Windows(_) => match terminal.read_or_wake()? {
                    Some(Key::INTERRUPT) => {
                        terminal.print("^C\n")?;
                        return Ok(Outcome::Ended);
                    }
                    Some(Key::CLOSE) => return Ok(Outcome::Closed),
                    Some(_) => {}
                    None => {
                        terminal.take_other();
                    }
                },
            }
            if status(thread)? != Status::Running {
                return Ok(Outcome::Ended);
            }
        }
    }

    /// Returns the new program's thread.
    fn start(
        &self,
        file: &[u8],
        needs: &Needs,
        name: &str,
        arguments: &str,
        environment: &Environment,
    ) -> Result<u64, LoadError> {
        let child = Child::load(self.space, self.region, file)?;
        let mut page = Builder::new();
        let mut fits = page.argument(name);
        for argument in arguments.split_whitespace() {
            fits = fits.and(page.argument(argument));
        }
        for (name, value) in environment.iter() {
            fits = fits.and(page.variable(name, value));
        }
        let mut give = |page: &mut Builder, name, handle, rights| {
            let handle = child.grant(handle, rights, 0)?;
            fits = fits.and(page.capability(name, handle));
            Ok::<_, Error>(())
        };
        match self.mode {
            Mode::Windows(compositor) if needs.window => {
                give(&mut page, COMPOSITOR, compositor.0, rights::SEND)?;
            }
            Mode::Screen(display, keyboard) if needs.screen => {
                give(&mut page, DISPLAY, display.0.0, rights::SEND)?;
                give(&mut page, KEYBOARD, keyboard.0.0, rights::SEND)?;
            }
            _ => {}
        }
        give(&mut page, SPACE, child.space, rights::WRITE)?;
        if needs.memory > 0 {
            let memory = make_region(self.region, needs.memory)?;
            give(&mut page, MEMORY, memory, rights::WRITE)?;
            delete(memory)?;
        }
        for name in needs.files() {
            let handle = child.grant(start::file(name)?, rights::READ, 0)?;
            fits = fits.and(page.file(name, handle));
        }
        fits.map_err(|Full| Error::TooLong)?;
        child.describe(self.space, &page)?;
        let ended = copy(self.events.0, rights::SEND, ENDED)?;
        watch(child.thread, ended)?;
        delete(ended)?;
        child.start(0)?;
        child.forget_all_but_thread()?;
        Ok(child.thread)
    }
}
