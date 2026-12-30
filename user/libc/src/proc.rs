//! A private `/proc`, for ported programs that look for others there, such as `ps`.
//!
//! There is no list of everything that runs, and nobody to ask for one. A program whose needs
//! say `processes` gets the list of whoever starts it: that program itself, those that it
//! started and that still run, and the new one. With each comes a capability that can only
//! tell how long CPUs worked for it, and one that can only tell how much memory it has. So
//! seeing a program there gives no way to end it. That takes `processes end`.
//!
//! All files here exist only in the program that reads them, and only after it called
//! [`show`]. New programs that others start later aren't in the list. Those that end go away.

use crate::{
    Local,
    descriptors::O_ACCESS,
    files::{Failure, Name},
    heap, system,
};
use abi::{Error, FRAME_SIZE, NO_CAPABILITY, kind};
use alloc::{format, string::String, vec::Vec};
use core::{
    cell::RefCell,
    sync::atomic::{AtomicU64, Ordering},
};
use rt::{
    clock,
    loader::{fill, read_shared},
    object::{Status, cpu_time, make, status},
    pool::{Supply, Viewer},
    shell::PROCESSES,
    start,
};

/// In milliseconds since boot.
static STARTED: AtomicU64 = AtomicU64::new(0);

/// Notes when this program started.
pub fn note_start() {
    STARTED.store(clock(), Ordering::Relaxed);
}

pub fn started() -> u64 {
    STARTED.load(Ordering::Relaxed)
}

/// What the list says about a program.
#[derive(Clone)]
pub struct Entry {
    pub process: i32,
    pub group: i32,
    /// In milliseconds since boot.
    pub started: u64,
    /// How long CPUs had worked for it when the list was made, in microseconds.
    pub used: u64,
    /// Its thread, only to read, or [`NO_CAPABILITY`].
    pub thread: u64,
    /// See [`Viewer`].
    pub viewer: u64,
    /// See [`rt::pool::Ender`].
    pub ender: u64,
    pub name: String,
    /// What it was started with, each with a zero at the end.
    pub arguments: Vec<u8>,
}

const NUMBERS: usize = 9;
/// A longer list loses arguments.
const MAX_PAGES: usize = 16;
const PAGE: usize = FRAME_SIZE as usize;

/// Writes the list into new pages, which start with its length. The last one must be the
/// program that gets it.
pub fn write_list(entries: &[Entry], supply: &Supply) -> Result<Vec<u64>, Error> {
    let size = |entry: &Entry| NUMBERS * 8 + entry.name.len() + entry.arguments.len();
    let mut room = MAX_PAGES * PAGE - 8;
    let without: usize = entries
        .iter()
        .map(|entry| size(entry) - entry.arguments.len())
        .sum();
    room = room.checked_sub(without).ok_or(Error::TooLong)?;
    let mut bytes = Vec::from([0; 8]);
    for entry in entries {
        let arguments = match room.checked_sub(entry.arguments.len()) {
            Some(rest) => {
                room = rest;
                &entry.arguments[..]
            }
            None => &[],
        };
        let numbers: [u64; NUMBERS] = [
            entry.process as u64,
            entry.group as u64,
            entry.started,
            entry.used,
            entry.thread,
            entry.viewer,
            entry.ender,
            entry.name.len() as u64,
            arguments.len() as u64,
        ];
        bytes.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
        bytes.extend(entry.name.as_bytes());
        bytes.extend(arguments);
    }
    let length = bytes.len() as u64;
    bytes[..8].copy_from_slice(&length.to_le_bytes());
    let mut pages = Vec::new();
    for part in bytes.chunks(PAGE) {
        let page = make(supply, kind::FRAME)?;
        fill(heap::source().0, page, 0, part)?;
        pages.push(page);
    }
    Ok(pages)
}

fn read_list() -> Result<Vec<Entry>, Error> {
    let mut bytes = Vec::new();
    for (name, page) in start::page().capabilities() {
        if name == PROCESSES {
            let place = bytes.len();
            bytes.resize(place + PAGE, 0);
            read_shared(heap::source().0, page, &mut bytes[place..])?;
        }
    }
    parse(&bytes).ok_or(Error::BadArgument)
}

fn parse(bytes: &[u8]) -> Option<Vec<Entry>> {
    if bytes.is_empty() {
        return Some(Vec::new());
    }
    let (length, _) = bytes.split_first_chunk()?;
    let mut rest = bytes.get(8..u64::from_le_bytes(*length) as usize)?;
    let mut entries = Vec::new();
    while !rest.is_empty() {
        let mut numbers = [0; NUMBERS];
        for number in &mut numbers {
            let (first, after) = rest.split_first_chunk()?;
            *number = u64::from_le_bytes(*first);
            rest = after;
        }
        let [
            process,
            group,
            started,
            used,
            thread,
            viewer,
            ender,
            name,
            arguments,
        ] = numbers;
        let (name, after) = rest.split_at_checked(name as usize)?;
        let (arguments, after) = after.split_at_checked(arguments as usize)?;
        rest = after;
        entries.push(Entry {
            process: process as i32,
            group: group as i32,
            started,
            used,
            thread,
            viewer,
            ender,
            name: str::from_utf8(name).ok()?.into(),
            arguments: arguments.into(),
        });
    }
    Some(entries)
}

struct Program {
    entry: Entry,
    /// It's the program that this runs in.
    is_own: bool,
    /// When this looked at its time last.
    looked: u64,
    is_busy: bool,
}

impl Program {
    fn runs(&self) -> bool {
        match self.entry.thread {
            NO_CAPABILITY => true,
            thread => status(thread) == Ok(Status::Running),
        }
    }

    /// Asks how long CPUs worked for it, and compares that with the last time.
    fn look(&mut self) {
        /// Several files say whether it's busy, and all should agree.
        const AGAIN_AFTER: u64 = 100;
        /// In microseconds, for the first look, which is soon after the start.
        const LEAST: u64 = 100;
        let used = match self.entry.thread {
            _ if self.is_own => system::own_cpu_time(),
            NO_CAPABILITY => return,
            thread => cpu_time(thread).unwrap_or(self.entry.used),
        };
        let now = clock();
        if self.looked == 0 || now - self.looked >= AGAIN_AFTER {
            let passed = match self.looked {
                0 => 0,
                before => now - before,
            };
            // Even one that sleeps gets some microseconds now and then, so this asks for 1%.
            let enough = (passed * 10).max(LEAST);
            self.is_busy = used.saturating_sub(self.entry.used) >= enough;
            self.looked = now;
            self.entry.used = used;
        }
    }

    /// In pages.
    fn memory(&self) -> u64 {
        match self.entry.viewer {
            NO_CAPABILITY => 0,
            viewer => Viewer(viewer).held().unwrap_or(0),
        }
    }

    /// `R` if CPUs worked for it since the last look, at least a little. The kernel doesn't say more.
    fn state(&self) -> char {
        match self.is_busy || self.is_own {
            true => 'R',
            false => 'S',
        }
    }

    fn file(&mut self, name: &str) -> Vec<u8> {
        self.look();
        let state = self.state();
        let memory = self.memory();
        let Entry {
            process,
            group,
            started,
            used,
            ..
        } = self.entry;
        let parent = if process == SHELL { 0 } else { SHELL };
        let name_of = &self.entry.name;
        match name {
            "cmdline" => self.entry.arguments.clone(),
            "comm" => format!("{name_of}\n").into(),
            "statm" => format!("{memory} {memory} 0 0 0 {memory} 0\n").into(),
            "status" => {
                let user = system::user_number();
                let ids = format!("{user}\t{user}\t{user}\t{user}");
                let size = memory * FRAME_SIZE / 1024;
                format!(
                    "Name:\t{name_of}\nState:\t{state}\nTgid:\t{process}\nPid:\t{process}\n\
                     PPid:\t{parent}\nUid:\t{ids}\nGid:\t{ids}\nVmSize:\t{size} kB\n\
                     VmRSS:\t{size} kB\nThreads:\t1\n"
                )
                .into()
            }
            _ => {
                let used = used / MICROSECONDS_PER_TICK;
                let started = started / MILLISECONDS_PER_TICK;
                let size = memory * FRAME_SIZE;
                // After the terminal come the group in front, which nobody tells, flags and
                // page faults.
                format!(
                    "{process} ({name_of}) {state} {parent} {group} {SHELL} {TERMINAL} -1 \
                     0 0 0 0 0 {used} 0 0 0 20 0 1 0 {started} {size} {memory} {} \
                     0 0 0 0 0 0 0 0 0 0 0 0 17 0 0 0 0 0 0\n",
                    u64::MAX
                )
                .into()
            }
        }
    }
}

/// Every program is number 1 for itself, and so that's the one that made the list. It's the
/// session of all of them, too.
const SHELL: i32 = 1;
/// The device number of `/dev/tty`, as Linux has it.
pub const TERMINAL: u64 = 5 << 8;
/// As `sysconf` says.
const MICROSECONDS_PER_TICK: u64 = 10_000;
const MILLISECONDS_PER_TICK: u64 = 10;

/// None until someone calls [`show`].
static PROGRAMS: Local<Option<Vec<Program>>> = Local::new(None);

/// From now on, this program has a `/proc`. In it, and for `getpid` and `kill`, programs have
/// the numbers that they have for whoever started this one, if that's in the needs.
pub fn show() -> Result<(), Error> {
    let entries = read_list()?.into_iter().map(|entry| Program {
        entry,
        is_own: false,
        looked: 0,
        is_busy: false,
    });
    let mut entries: Vec<_> = entries.collect();
    if let Some(own) = entries.last_mut() {
        own.is_own = true;
    }
    PROGRAMS.with(|programs| *programs = Some(entries));
    Ok(())
}

fn with_programs<R>(f: impl FnOnce(&mut Vec<Program>) -> R) -> Option<R> {
    PROGRAMS.with(|programs| programs.as_mut().map(f))
}

/// The number and the group of this program.
pub fn own_numbers() -> Option<(i32, i32)> {
    let own = |programs: &mut Vec<Program>| {
        let own = &programs.last()?.entry;
        Some((own.process, own.group))
    };
    with_programs(own).flatten()
}

/// The programs in the list, by their number, group and what can end them.
pub fn all() -> Vec<(i32, i32, u64)> {
    let all = |programs: &mut Vec<Program>| {
        let all = programs.iter().filter(|program| program.runs());
        let all = all.map(|Program { entry, .. }| (entry.process, entry.group, entry.ender));
        all.collect()
    };
    with_programs(all).unwrap_or_default()
}

const DIRECTORY: &str = "proc";
const FILES: [&str; 5] = ["loadavg", "meminfo", "stat", "uptime", "tty/drivers"];
const FILES_OF_PROGRAMS: [&str; 5] = ["cmdline", "comm", "stat", "statm", "status"];

/// What a path in here leads to.
enum Place {
    Top,
    /// `tty`
    Terminals,
    Program,
    File(&'static str),
    FileOf(i32, &'static str),
}

fn find(name: &Name) -> Option<Place> {
    let path = str::from_utf8(name.get()).ok()?.strip_prefix(DIRECTORY)?;
    let of = |programs: &mut Vec<Program>| {
        if path.is_empty() {
            return Some(Place::Top);
        }
        let path = path.strip_prefix('/')?;
        if path == "tty" {
            return Some(Place::Terminals);
        }
        if let Some(file) = FILES.into_iter().find(|file| *file == path) {
            return Some(Place::File(file));
        }
        let (number, file) = path.split_once('/').unwrap_or((path, ""));
        let place = match number {
            "self" => programs.len().checked_sub(1)?,
            _ => {
                let number: i32 = number.parse().ok()?;
                let is_it = |program: &Program| program.entry.process == number;
                programs.iter().position(is_it)?
            }
        };
        if !programs[place].runs() {
            return None;
        }
        if file.is_empty() {
            return Some(Place::Program);
        }
        let file = FILES_OF_PROGRAMS.into_iter().find(|name| *name == file)?;
        Some(Place::FileOf(programs[place].entry.process, file))
    };
    with_programs(of).flatten()
}

pub(crate) fn is_directory(name: &Name) -> bool {
    matches!(
        find(name),
        Some(Place::Top | Place::Terminals | Place::Program)
    )
}

/// Calls `f` with the next name in a directory, like [`crate::files::list`]. None if this
/// isn't one of those here.
pub(crate) fn list(name: &Name, next: &mut usize, f: impl FnOnce(&[u8], bool)) -> Option<bool> {
    let fixed = |names: &[&str], next: &mut usize, f: &mut dyn FnMut(&str)| {
        let name = names.get(*next);
        name.into_iter().for_each(|name| f(name));
        *next += 1;
        name.is_some()
    };
    let mut f = Some(f);
    let mut tell = |name: &str, is_directory| {
        if let Some(f) = f.take() {
            f(name.as_bytes(), is_directory);
        }
    };
    match find(name)? {
        Place::Program => Some(fixed(&FILES_OF_PROGRAMS, next, &mut |name| {
            tell(name, false)
        })),
        Place::Terminals => Some(fixed(&["drivers"], next, &mut |name| tell(name, false))),
        Place::Top => with_programs(|programs| {
            while let Some(program) = programs.get(*next) {
                *next += 1;
                if program.runs() {
                    tell(&format!("{}", program.entry.process), true);
                    return true;
                }
            }
            let place = *next - programs.len();
            *next += 1;
            match FILES.get(place) {
                Some(file) => match file.split_once('/') {
                    Some((directory, _)) => tell(directory, true),
                    None => tell(file, false),
                },
                None if place == FILES.len() && !programs.is_empty() => tell("self", true),
                None => return false,
            }
            true
        }),
        _ => None,
    }
}

/// An open file. What is in it gets written down when someone reads its start.
pub struct Report {
    place: Place,
    text: RefCell<Vec<u8>>,
}

pub(crate) fn file(name: &Name) -> Option<Report> {
    let place = find(name)?;
    matches!(place, Place::File(_) | Place::FileOf(..)).then(|| Report {
        place,
        text: RefCell::default(),
    })
}

/// Nobody can write to any of them.
pub fn check_flags(flags: i32) -> Result<(), Failure> {
    match flags & O_ACCESS {
        0 => Ok(()),
        _ => Err(Failure::NotAllowed),
    }
}

impl Report {
    pub fn read(&self, from: usize, to: &mut [u8]) -> Result<usize, Failure> {
        if from == 0 {
            let text = match self.place {
                Place::FileOf(process, file) => with_programs(|programs| {
                    let is_it = |program: &&mut Program| program.entry.process == process;
                    let program = programs.iter_mut().find(is_it);
                    let program = program.filter(|program| program.runs());
                    program.map(|program| program.file(file))
                })
                .flatten()
                // What Linux says for a program that ended, `ESRCH`.
                .ok_or(Failure::NoProcess)?,
                Place::File(file) => about_everything(file),
                _ => Vec::new(),
            };
            self.text.replace(text);
        }
        let text = self.text.borrow();
        let rest = text.get(from..).unwrap_or_default();
        let count = rest.len().min(to.len());
        to[..count].copy_from_slice(&rest[..count]);
        Ok(count)
    }
}

/// Files that aren't about one program. They only have what this program may know.
fn about_everything(file: &str) -> Vec<u8> {
    let now = clock();
    match file {
        // Nobody counts who waits for a CPU, so nobody can say. Zeros would look like an answer.
        "loadavg" => "nan nan nan 0/0 0\n".into(),
        "meminfo" => {
            // Whoever may ask for memory may know how much there is.
            let usage = heap::pool().and_then(|pool| pool.usage().ok());
            let (total, free) = usage.map_or((0, 0), |usage| (usage.total, usage.free));
            let [total, free] = [total, free].map(|frames| frames * FRAME_SIZE / 1024);
            let mut text =
                format!("MemTotal: {total} kB\nMemFree: {free} kB\nMemAvailable: {free} kB\n");
            for name in [
                "Buffers",
                "Cached",
                "SwapCached",
                "SwapTotal",
                "SwapFree",
                "Shmem",
            ] {
                text += &format!("{name}: 0 kB\n");
            }
            text.into()
        }
        // The second column of this is what finds the terminal by its number.
        "tty/drivers" => "/dev/tty /dev/tty 5 0 system:/dev/tty\n".into(),
        "uptime" => {
            let idle = now.saturating_sub(busy() / 1000);
            let [now, idle] = [now, idle].map(|time| (time / 1000, time % 1000 / 10));
            format!("{}.{:02} {}.{:02}\n", now.0, now.1, idle.0, idle.1).into()
        }
        _ => {
            // Only what the programs in the list did. For all others, this doesn't know better
            // than that nobody was busy.
            let busy = busy() / MICROSECONDS_PER_TICK;
            let idle = (now / MILLISECONDS_PER_TICK).saturating_sub(busy);
            let times = format!("{busy} 0 0 {idle} 0 0 0 0 0 0");
            let count = all().len();
            format!(
                "cpu  {times}\ncpu0 {times}\nctxt 0\nbtime {}\nprocesses {count}\n\
                 procs_running 1\nprocs_blocked 0\n",
                rt::date_at_boot()
            )
            .into()
        }
    }
}

/// How long CPUs worked for all programs in the list, in microseconds, also for those that
/// ended.
fn busy() -> u64 {
    let sum = |programs: &mut Vec<Program>| {
        programs.iter_mut().for_each(Program::look);
        programs.iter().map(|program| program.entry.used).sum()
    };
    with_programs(sum).unwrap_or(0)
}
