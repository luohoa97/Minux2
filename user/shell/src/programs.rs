//! The programs that the shell starts. Their memory comes from the shell's own.

use crate::{MEMORY, SPACE};
use abi::{Error, kind, rights};
use rt::{
    Endpoint, Notification,
    display::Display,
    keyboard::Keyboard,
    line,
    loader::{Child, LoadError},
    object::{Status, copy, delete, make, make_region, reset, status, watch},
    shell::{IN_WINDOW, MEMORY_FRAMES},
};
use window::Terminal;

/// For the memory of one program, in frames.
const FRAMES: u64 = 160;
/// How many can run at the same time in windows.
const MAX: usize = 3;
/// The same for a large program. There can be one more of those.
const LARGE_FRAMES: u64 = 5500;

#[derive(Clone, Copy)]
pub struct Program {
    pub name: &'static str,
    pub file: &'static [u8],
    /// Untyped memory for the program to use, in frames.
    pub memory: u64,
    /// A file to hand over, which makes this a large program.
    pub data: Option<u64>,
}

impl Program {
    pub const fn small(name: &'static str, file: &'static [u8]) -> Self {
        Self {
            name,
            file,
            memory: MEMORY_FRAMES,
            data: None,
        }
    }
}

/// What programs get.
#[derive(Clone, Copy)]
enum Mode {
    Screen(Display, Keyboard),
    Windows(Endpoint),
}

#[derive(Clone, Copy)]
struct Slot {
    region: u64,
    running: Option<Running>,
    /// How the last one ended, until someone saw it.
    ended: Option<(&'static str, Status)>,
}

#[derive(Clone, Copy)]
struct Running {
    name: &'static str,
    thread: u64,
}

pub struct Programs {
    mode: Mode,
    /// Gets the bit `1 + i` when program `i` ends. The first is the window's.
    ended: Notification,
    /// The last one is for a large program.
    slots: [Option<Slot>; MAX + 1],
}

impl Programs {
    pub fn on_screen(display: Display, keyboard: Keyboard) -> Result<Self, Error> {
        let ended = Notification(make(MEMORY, kind::NOTIFICATION)?);
        Self::new(Mode::Screen(display, keyboard), ended, 1, false)
    }

    /// Needs [`LARGE_FRAMES`] more memory for a large program.
    pub fn in_windows(
        terminal: &Terminal,
        compositor: Endpoint,
        large: bool,
    ) -> Result<Self, Error> {
        let ended = terminal.notification().ok_or(Error::BadArgument)?;
        Self::new(Mode::Windows(compositor), ended, MAX, large)
    }

    fn new(mode: Mode, ended: Notification, count: usize, large: bool) -> Result<Self, Error> {
        let new = |frames| {
            Ok::<_, Error>(Slot {
                region: make_region(MEMORY, frames)?,
                running: None,
                ended: None,
            })
        };
        let mut slots = [None; MAX + 1];
        for slot in &mut slots[..count] {
            *slot = Some(new(FRAMES)?);
        }
        if large {
            slots[MAX] = Some(new(LARGE_FRAMES)?);
        }
        Ok(Self { mode, ended, slots })
    }

    pub fn have_windows(&self) -> bool {
        matches!(self.mode, Mode::Windows(_))
    }

    /// Starts a program. Without windows, also waits until it ends.
    pub fn run(
        &mut self,
        terminal: &mut Terminal,
        program: Program,
        argument: u64,
    ) -> Result<(), Error> {
        let name = program.name;
        let fitting = match program.data {
            None => 0..MAX,
            Some(_) => MAX..MAX + 1,
        };
        let mut slots = self.slots.iter_mut().enumerate();
        let mut slots = slots.by_ref().filter(|(i, _)| fitting.contains(i));
        let free = slots
            .find_map(|(i, slot)| Some((i, slot.as_mut()?)).filter(|(_, s)| s.running.is_none()));
        let Some((i, slot)) = free else {
            return match program.data {
                None => terminal.print("Too many programs. Stop one first\n"),
                Some(_) => terminal.print(line!("{name}: already running\n").as_str()),
            };
        };
        match start(
            self.mode,
            slot.region,
            program,
            argument,
            self.ended,
            2 << i,
        ) {
            Ok(thread) => slot.running = Some(Running { name, thread }),
            Err(error) => {
                reset(slot.region)?;
                let text = line!("{name}: can't start it: {error:?}\n");
                return terminal.print(text.as_str());
            }
        }
        if !self.have_windows() {
            self.ended.wait()?;
            self.free_ended()?;
            terminal.show_cursor(true)?;
            terminal.clear()?;
        }
        Ok(())
    }

    /// Frees programs that ended while the user types. The next
    /// [`Self::report`] tells about them.
    pub fn clean_up(&mut self, terminal: &mut Terminal) -> Result<(), Error> {
        terminal.take_other();
        self.free_ended()
    }

    fn free_ended(&mut self) -> Result<(), Error> {
        for slot in self.slots.iter_mut().flatten() {
            let Some(Running { name, thread }) = slot.running else {
                continue;
            };
            let how = status(thread)?;
            if how != Status::Running {
                slot.free(thread)?;
                slot.ended = Some((name, how));
            }
        }
        Ok(())
    }

    /// Says which programs crashed.
    pub fn report(&mut self, terminal: &mut Terminal) -> Result<(), Error> {
        for slot in self.slots.iter_mut().flatten() {
            match slot.ended.take() {
                None | Some((_, Status::Exited(0))) => {}
                Some((name, how)) => {
                    terminal.print(line!("{name}: {how:?}\n").as_str())?;
                }
            }
        }
        Ok(())
    }

    pub fn list(&mut self, terminal: &mut Terminal) -> Result<(), Error> {
        let mut any = false;
        for (number, slot) in (1..).zip(self.slots.iter().flatten()) {
            if let Some(Running { name, .. }) = slot.running {
                any = true;
                terminal.print(line!("{number}  {name}\n").as_str())?;
            }
        }
        match any {
            true => Ok(()),
            false => terminal.print("Nothing is running\n"),
        }
    }

    /// Ends a program, whatever it does. Returns whether there was one.
    pub fn stop(&mut self, number: usize) -> Result<bool, Error> {
        let slot = number.checked_sub(1).and_then(|i| self.slots.get_mut(i));
        let Some(slot) = slot.and_then(Option::as_mut) else {
            return Ok(false);
        };
        match slot.running {
            Some(Running { thread, .. }) => slot.free(thread).map(|()| true),
            None => Ok(false),
        }
    }
}

impl Slot {
    fn free(&mut self, thread: u64) -> Result<(), Error> {
        self.running = None;
        delete(thread)?;
        // This ends the program too, if it still runs.
        reset(self.region)
    }
}

/// Returns the new program's thread.
fn start(
    mode: Mode,
    region: u64,
    program: Program,
    argument: u64,
    ended: Notification,
    bit: u64,
) -> Result<u64, LoadError> {
    let child = Child::load(SPACE, region, program.file)?;
    // What `rt::shell` expects, in this order.
    let argument = match mode {
        Mode::Screen(display, keyboard) => {
            child.grant(display.0.0, rights::SEND, 0)?;
            child.grant(keyboard.0.0, rights::SEND, 0)?;
            argument & !IN_WINDOW
        }
        Mode::Windows(compositor) => {
            child.grant(compositor.0, rights::SEND, 0)?;
            child.grant(child.space, rights::WRITE, 0)?;
            let memory = make_region(region, program.memory)?;
            child.grant(memory, rights::WRITE, 0)?;
            delete(memory)?;
            if let Some(data) = program.data {
                child.grant(data, rights::READ, 0)?;
            }
            argument | IN_WINDOW
        }
    };
    let ended = copy(ended.0, rights::SEND, bit)?;
    watch(child.thread, ended)?;
    delete(ended)?;
    child.start(argument)?;
    delete(child.space)?;
    delete(child.capabilities)?;
    Ok(child.thread)
}
