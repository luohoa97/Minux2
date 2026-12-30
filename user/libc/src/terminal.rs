//! The terminal, for programs that have one. Its input comes a line at a time, which
//! people can edit, or as it is, if the program asks for that with `tcsetattr`.

use crate::{
    Local,
    descriptors::{Open, What, fail, get, is_terminal},
    events::{IN, wait, wait_until_ready},
    files::Failure,
    lock::{self, hold},
    news,
    posix::{EINVAL, set_errno, set_output},
    processes, pty, signals,
};
use abi::{Error, rights};
use alloc::{collections::VecDeque, vec::Vec};
use core::ffi::c_void;
use rt::{
    Endpoint, Notification, clock,
    keyboard::{Decoder, Key},
    object::{copy, delete},
    terminal::Terminal,
};

struct Lines {
    terminal: Terminal,
    modes: Modes,
    decoder: Decoder,
    /// The line that someone types, until it's done.
    line: Vec<u8>,
    /// What the program can read.
    ready: VecDeque<u8>,
    /// Whether the input ends after that. More can follow, if the program asks again.
    ends: bool,
    /// Whether new input is for this program, and not for one that it started.
    listens: bool,
    /// The same for a new size.
    watches_size: bool,
    /// The size that the program knows about.
    size: Option<(usize, usize)>,
    /// Whether control and C is a signal, and not input.
    interrupts: Option<bool>,
    /// The group of programs that has the terminal now.
    foreground: i32,
    /// The terminal is gone.
    is_broken: bool,
}

/// `struct termios`.
#[derive(Clone, Copy)]
#[repr(C)]
pub struct Modes {
    input: u32,
    output: u32,
    control: u32,
    local: u32,
    line: u8,
    keys: [u8; 32],
    speeds: [u32; 2],
}

const _: () = assert!(size_of::<Modes>() == 60);

// Bits of `input`, `output` and `local`.
const ICRNL: u32 = 0o400;
const IXON: u32 = 0o2000;
const OPOST: u32 = 1;
const ONLCR: u32 = 4;
const ISIG: u32 = 1;
const ICANON: u32 = 2;
const ECHO: u32 = 0o10;
const ECHOE: u32 = 0o20;
const ECHOK: u32 = 0o40;
const IEXTEN: u32 = 0o100_000;
/// `CS8`, `CREAD` and `B38400`.
const CONTROL: u32 = 0o277;
const SPEED: u32 = 0o17;

// Places in `keys`.
const VINTR: usize = 0;
const VTIME: usize = 5;
const VMIN: usize = 6;

impl Modes {
    pub const LINES: Self = Self {
        input: ICRNL | IXON,
        output: OPOST | ONLCR,
        control: CONTROL,
        local: ISIG | ICANON | ECHO | ECHOE | ECHOK | IEXTEN,
        line: 0,
        keys: {
            // Interrupt, quit, erase, kill, end, time, least, switch, start, stop,
            // suspend, end of line, reprint, discard, erase word, next as it is.
            const KEYS: [u8; 16] = [3, 28, 127, 21, 4, 0, 1, 0, 17, 19, 26, 0, 18, 15, 23, 22];
            let mut keys = [0; 32];
            let mut i = 0;
            while i < KEYS.len() {
                keys[i] = KEYS[i];
                i += 1;
            }
            keys
        },
        speeds: [SPEED; 2],
    };

    fn has_lines(&self) -> bool {
        self.local & ICANON != 0
    }

    fn echoes(&self) -> bool {
        self.local & ECHO != 0
    }
}

static LINES: Local<Option<Lines>> = Local::new(None);

/// Has the files that lead to a terminal lead to this one. Call this after
/// [`crate::init`].
pub fn use_terminal(console: Endpoint) -> Result<(), Error> {
    let lines = Lines {
        // It only listens once the program wants input. Until then, that's for whoever
        // started it.
        terminal: Terminal::quiet(console, news::notification()?),
        modes: Modes::LINES,
        decoder: Decoder::default(),
        line: Vec::new(),
        ready: VecDeque::new(),
        ends: false,
        listens: false,
        watches_size: false,
        size: None,
        interrupts: None,
        foreground: processes::OWN_GROUP,
        is_broken: false,
    };
    LINES.with(|all| *all = Some(lines));
    set_output(|text| {
        with(|lines| {
            // It's only gone when the shell is, and that ends this program too.
            let _ = lines.terminal.write(text);
        });
    });
    Ok(())
}

fn with<R>(f: impl FnOnce(&mut Lines) -> R) -> Option<R> {
    LINES.with(|lines| lines.as_mut().map(f))
}

pub fn is_there() -> bool {
    with(|_| ()).is_some()
}

/// Whether a read has something to return. Without a terminal, that's the end.
pub fn has_input() -> bool {
    with(|lines| {
        // The input is for someone else.
        if lines.foreground != processes::OWN_GROUP {
            return false;
        }
        if lines.watch_size().and_then(|()| lines.pull()).is_err() {
            lines.is_broken = true;
        }
        !lines.ready.is_empty() || lines.ends || lines.is_broken
    })
    .unwrap_or(true)
}

/// Returns 0 at the end of the input. In a program with one thread, a signal interrupts it.
pub fn read(open: &Open, to: &mut [u8]) -> Result<usize, Failure> {
    let handled = signals::interrupting();
    let is_interrupted = || !lock::is_on() && signals::interrupting() != handled;
    let modes = with(|lines| lines.modes);
    match modes {
        Some(modes) if !modes.has_lines() && modes.keys[VMIN] == 0 => {
            let end = clock() + u64::from(modes.keys[VTIME]) * 100;
            wait(
                Some(end),
                || (has_input() || is_interrupted()).then_some(()),
                || None,
            );
        }
        _ if open.is_impatient.get() => wait_until_ready(open, IN)?,
        _ => {
            wait(
                None,
                || (has_input() || is_interrupted()).then_some(()),
                || None,
            );
        }
    }
    if is_interrupted() && !has_input() {
        return Err(Failure::Interrupted);
    }
    with(|lines| {
        if lines.is_broken {
            return Err(Failure::Broken);
        }
        let mut count = lines.ready.len().min(to.len());
        if lines.modes.has_lines()
            && let Some(end) = lines.ready.iter().position(|byte| *byte == b'\n')
        {
            count = count.min(end + 1);
        }
        for (to, byte) in to.iter_mut().zip(lines.ready.drain(..count)) {
            *to = byte;
        }
        if count == 0 {
            lines.ends = false;
        }
        Ok(count)
    })
    .unwrap_or(Ok(0))
}

impl Lines {
    /// Takes over what someone typed.
    fn pull(&mut self) -> Result<(), Error> {
        if !self.listens {
            self.terminal.listen()?;
            self.listens = true;
        }
        loop {
            let (bytes, count) = self.terminal.read_bytes()?;
            if count == 0 {
                return Ok(());
            }
            for byte in &bytes[..count] {
                if self.modes.has_lines() {
                    if let Some(key) = self.decoder.push(*byte) {
                        self.edit(key)?;
                    }
                } else {
                    let byte = match *byte {
                        b'\r' if self.modes.input & ICRNL != 0 => b'\n',
                        byte => byte,
                    };
                    self.ready.push_back(byte);
                    if self.modes.echoes() {
                        self.terminal.write(&[byte])?;
                    }
                }
            }
        }
    }

    fn hand_to(&mut self, group: i32) {
        self.foreground = group;
        // The others may have listened.
        (self.listens, self.watches_size) = (false, false);
        if group != processes::OWN_GROUP {
            self.pass_to(group);
        }
    }

    /// It's refused if this program didn't get to say that.
    fn pass_to(&mut self, group: i32) {
        self.listens = false;
        let _ = self.terminal.pass_to(group as u32);
    }

    /// Asks to hear about a new size, if the program does something about that.
    fn watch_size(&mut self) -> Result<(), Error> {
        if self.watches_size || signals::is_ignored(signals::SIGWINCH) {
            return Ok(());
        }
        self.terminal.watch_size(news::RESIZED)?;
        self.watches_size = true;
        // It may have changed while another program had the terminal.
        if self.size.is_some() && self.size != self.terminal.size().ok() {
            let news = copy(news::notification()?.0, rights::SEND, news::RESIZED)?;
            let result = Notification(news).notify();
            delete(news)?;
            result?;
        }
        Ok(())
    }

    fn echo(&self, text: &[u8]) -> Result<(), Error> {
        match self.modes.echoes() {
            true => self.terminal.write(text),
            false => Ok(()),
        }
    }

    fn edit(&mut self, key: Key) -> Result<(), Error> {
        const KILL: Key = Key::control(b'u');
        const END: Key = Key::control(b'd');
        match key {
            Key::ENTER => {
                self.line.push(b'\n');
                self.ready.extend(self.line.drain(..));
                self.echo(b"\n")
            }
            // The line goes to the program as it is. If it's empty, that means that
            // there is no more.
            END => {
                self.ends = self.line.is_empty();
                self.ready.extend(self.line.drain(..));
                Ok(())
            }
            Key::BACKSPACE => match self.line.pop() {
                Some(_) => self.echo(b"\x08 \x08"),
                None => Ok(()),
            },
            KILL => {
                let count = self.line.drain(..).count();
                (0..count).try_for_each(|_| self.echo(b"\x08 \x08"))
            }
            // Looks like a space, so that everything takes up one column.
            Key::TAB => {
                self.line.push(b'\t');
                self.echo(b" ")
            }
            key => match key.character() {
                Some(byte) => {
                    self.line.push(byte);
                    self.echo(&[byte])
                }
                None => Ok(()),
            },
        }
    }

    fn set_modes(&mut self, modes: Modes) {
        if !modes.has_lines() {
            // What someone typed too early.
            self.ready.extend(self.line.drain(..));
        }
        self.modes = modes;
        let interrupts = modes.local & ISIG != 0 && modes.keys[VINTR] == 3;
        // If another program has the terminal, that one gets told, and ends this one.
        if Some(interrupts) != self.interrupts && self.terminal.catch_interrupts(interrupts).is_ok()
        {
            self.interrupts = Some(interrupts);
        }
    }
}

/// Someone pressed control and C.
pub fn interrupted() {
    let group = with(|lines| {
        if lines.modes.echoes() {
            let _ = lines.terminal.write(b"^C");
        }
        lines.foreground
    });
    match group {
        Some(processes::OWN_GROUP) => signals::deliver(signals::SIGINT),
        Some(group) => {
            let _ = processes::signal_group(group, signals::SIGINT);
        }
        None => {}
    }
}

/// The terminal has another size.
pub fn resized() {
    with(|lines| lines.size = lines.terminal.size().ok());
    signals::deliver(signals::SIGWINCH);
}

/// Has a group of programs take over the terminal.
pub fn hand_to(group: i32) {
    with(|lines| lines.hand_to(group));
}

/// A capability for a program that also uses this terminal, in one of the groups. If this
/// program has the terminal, so do the others in its group, until it reads again.
pub fn share(group: i32) -> Option<u64> {
    with(|lines| {
        if group == processes::OWN_GROUP && lines.foreground == group {
            lines.pass_to(group);
        }
        lines.terminal.share(group as u32).ok()
    })
    .flatten()
}

/// Call this when such a program ended. It may have left the terminal in any state.
pub fn take_back(crashed: bool) {
    /// Leaves the second screen.
    const FIRST_SCREEN: &[u8] = b"\x1b[?1047l";
    /// No colors, and a cursor.
    const TIDY: &[u8] = b"\x1b[0m\x1b[?25h";
    with(|lines| {
        (lines.listens, lines.watches_size) = (false, false);
        if crashed {
            let _ = lines.terminal.write(FIRST_SCREEN);
            let _ = lines.terminal.write(TIDY);
        }
    });
}

const TIOCGPGRP: u64 = 0x540f;
const TIOCSPGRP: u64 = 0x5410;
const TIOCGWINSZ: u64 = 0x5413;

/// `struct winsize`. The size in pixels is unknown.
#[repr(C)]
struct Size {
    rows: u16,
    columns: u16,
    pixels: [u16; 2],
}

/// Knows a terminal's size, and whose turn it is.
///
/// # Safety
/// `argument` must be valid for what the request reads or writes.
pub unsafe fn control(request: u64, argument: *mut c_void) -> i32 {
    let result = with(|lines| {
        // SAFETY: the caller guarantees it.
        unsafe {
            match request {
                TIOCGWINSZ => {
                    let (columns, rows) = lines.terminal.size().map_err(|_| Failure::Broken)?;
                    lines.size = Some((columns, rows));
                    let limit = |count: usize| count.try_into().unwrap_or(u16::MAX);
                    argument.cast::<Size>().write(Size {
                        rows: limit(rows),
                        columns: limit(columns),
                        pixels: [0; 2],
                    });
                }
                TIOCGPGRP => argument.cast::<i32>().write(lines.foreground),
                TIOCSPGRP => lines.hand_to(argument.cast::<i32>().read()),
                _ => return Err(Failure::BadArgument),
            }
        }
        Ok(())
    });
    match result {
        Some(result) => result.map_or_else(fail, |()| 0),
        None => fail(Failure::NotTerminal),
    }
}

/// The number of a terminal that this program made for others, from either side.
fn own_terminal(number: i32) -> Option<u32> {
    match &get(number).ok()?.what {
        What::Master(master) => Some(master.number()),
        What::Shell(number) => Some(*number),
        _ => None,
    }
}

/// Fails if that isn't the terminal.
fn check(number: i32) -> Result<(), Failure> {
    match is_terminal(&*get(number)?) {
        true => Ok(()),
        false => Err(Failure::NotTerminal),
    }
}

/// # Safety
/// `modes` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn tcgetattr(number: i32, modes: *mut Modes) -> i32 {
    let _lock = hold();
    if let Some(own) = own_terminal(number).and_then(pty::modes) {
        // SAFETY: the caller guarantees it.
        unsafe { modes.write(own) };
        return 0;
    }
    if let Err(why) = check(number) {
        return fail(why);
    }
    with(|lines| {
        // SAFETY: the caller guarantees it.
        unsafe { modes.write(lines.modes) };
    });
    0
}

/// # Safety
/// `modes` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn tcsetattr(number: i32, when: i32, modes: *const Modes) -> i32 {
    /// Everything is written at once, so there is nothing to wait for. This also throws
    /// away the input.
    const TCSAFLUSH: i32 = 2;
    let _lock = hold();
    if let Some(own) = own_terminal(number) {
        // SAFETY: the caller guarantees it.
        pty::set_modes(own, unsafe { *modes });
        return 0;
    }
    if let Err(why) = check(number) {
        return fail(why);
    }
    if !(0..=TCSAFLUSH).contains(&when) {
        return set_errno(EINVAL);
    }
    with(|lines| {
        if when == TCSAFLUSH && lines.foreground == processes::OWN_GROUP {
            let _ = lines.pull();
            lines.line.clear();
            lines.ready.clear();
        }
        // SAFETY: the caller guarantees it.
        lines.set_modes(unsafe { *modes });
    });
    0
}

#[unsafe(no_mangle)]
extern "C" fn tcgetpgrp(number: i32) -> i32 {
    let _lock = hold();
    if let Some(group) = own_terminal(number).and_then(pty::foreground) {
        return group;
    }
    let mut group = 0;
    // SAFETY: that's what the request writes.
    let result = check(number).map(|()| unsafe { control(TIOCGPGRP, (&raw mut group).cast()) });
    result.map_or_else(fail, |result| if result == 0 { group } else { result })
}

#[unsafe(no_mangle)]
extern "C" fn tcsetpgrp(number: i32, mut group: i32) -> i32 {
    let _lock = hold();
    // SAFETY: that's what the request reads.
    let result = check(number).map(|()| unsafe { control(TIOCSPGRP, (&raw mut group).cast()) });
    result.unwrap_or_else(fail)
}

/// Everything is written at once.
#[unsafe(no_mangle)]
extern "C" fn tcdrain(number: i32) -> i32 {
    check(number).map_or_else(fail, |()| 0)
}

#[unsafe(no_mangle)]
extern "C" fn tcflush(number: i32, _what: i32) -> i32 {
    check(number).map_or_else(fail, |()| 0)
}

#[unsafe(no_mangle)]
extern "C" fn tcflow(number: i32, _what: i32) -> i32 {
    check(number).map_or_else(fail, |()| 0)
}

/// # Safety
/// `modes` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn cfmakeraw(modes: *mut Modes) {
    // SAFETY: the caller guarantees it.
    let modes = unsafe { &mut *modes };
    modes.input &= !0o2753;
    modes.output &= !OPOST;
    modes.local &= !(ECHO | 0o100 | ICANON | ISIG | IEXTEN);
    modes.keys[VMIN] = 1;
    modes.keys[VTIME] = 0;
}

/// Speeds are for modems.
///
/// # Safety
/// `modes` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn cfgetospeed(modes: *const Modes) -> u32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*modes).speeds[1] }
}

/// # Safety
/// `modes` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn cfgetispeed(modes: *const Modes) -> u32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*modes).speeds[0] }
}

/// # Safety
/// `modes` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn cfsetspeed(modes: *mut Modes, speed: u32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*modes).speeds = [speed; 2] };
    0
}

/// # Safety
/// `modes` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn cfsetispeed(modes: *mut Modes, speed: u32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*modes).speeds[0] = speed };
    0
}

/// # Safety
/// `modes` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn cfsetospeed(modes: *mut Modes, speed: u32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*modes).speeds[1] = speed };
    0
}
