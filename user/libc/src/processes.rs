//! Other programs that this one starts, with `posix_spawn`. There is no `fork`.
//!
//! Only a program with memory for others can do that. A program that it starts gets what
//! its file of needs asks for, as far as this one has it, and the files 0 to 2 besides.
//! Of the files in its arguments, it gets those that the needs say it uses, and no others.
//! One that didn't come with the system gets only the terminal, some memory, and a directory
//! of its own to save things in. See [`downloads`]. The file of needs beside such a program
//! is only a list of what the program can ask the user for, see [`rt::permissions`].
//! The same goes for one that `hatpak` installed, which also gets to read its own files, and
//! the one that the user opens with it, see [`start_program`].
//! Nothing else reaches it, so what C code calls "inherited" is only that.
//!
//! The other program finds its open files on the start page, among the capabilities. The
//! name says which numbers they have and what they are, and the ones after it belong to
//! it too, if it takes more than one.

use crate::{
    Local,
    descriptors::{self, MAX_DESCRIPTORS, Open, ServedFile, What},
    downloads::{self, Hatpak, Identity},
    events::wait,
    files::{self, Failure, Kind, Name},
    heap,
    lock::hold,
    news, paths,
    pipes::{End, HANDLES, Pipe, Side},
    posix::{EBADF, EINVAL, ENOSYS, getenv, set_errno},
    proc::{self, Entry},
    pty, service, signals,
    system::{self, Usage},
    terminal, threads, wants,
};
use abi::{Error, FRAME_SIZE, NO_CAPABILITY, kind, rights};
use alloc::{boxed::Box, rc::Rc, string::String, vec::Vec};
use core::{
    ffi::{CStr, c_char},
    ptr::null_mut,
    sync::atomic::{AtomicU64, Ordering},
};
use elf::Elf;
use rt::{
    Endpoint, Notification,
    accounts::Accounts,
    bus,
    files::{WITHOUT_PRIVATE, flags},
    gpu3d,
    launcher::{self, Answer},
    loader::{self, LoadError},
    names::look_up,
    network::{self, MAX_RULES, host_in, www_form},
    object::{Status, copy, cpu_time, delete, make, status, watch},
    permissions, picker,
    pool::{Account, Ender, FOREVER, OWN, Supply, USABLE, Viewer},
    shell::{
        self, ACCOUNTS, BUS, CALLS, COMPOSITOR, CONFIRM, CONSOLE, ENDPOINT, GPU, HATPAKS, LAUNCHER,
        MEMORY, NETWORK, PERMISSIONS, PICKER, PICKER_FOR_PATHS, POOL, POWER, RESTART, SERVICES,
        SOUND, SPACE, STOP, SYSTEM,
    },
    start::{self, Builder, Directory, Full, Mode, Needs, Network, Want},
};

const ENOENT: i32 = 2;
const ESRCH: i32 = 3;
const E2BIG: i32 = 7;
const ENOEXEC: i32 = 8;
const ECHILD: i32 = 10;
const ENOMEM: i32 = 12;
const EACCES: i32 = 13;
const EILSEQ: i32 = 84;
const ENOTSUP: i32 = 95;

/// This program, and the group that it's in. Every program is number 1 for itself.
pub const OWN_GROUP: i32 = 1;

/// Where the programs are that come with the system, and the files that say what they
/// need. Nobody can add to either while Minux runs.
const PROGRAMS: &[u8] = b"usr/bin/";
const NEEDS: &[u8] = b"/usr/share/needs/";

/// What any other program gets.
const UNKNOWN: &str = "console\nmemory";
/// How long the file of needs beside such a program can be, in bytes.
const MAX_ASKED: usize = 4096;
/// Tells such a program where the directories of the user's are that it got. Its own is
/// `HOME`.
const USER_HOME: &str = "USER_HOME";
/// Where Qt, GTK and others look for icons and such. An installed program has its own.
const DATA: &str = "XDG_DATA_DIRS";
/// Where the desktop's settings are. An installed program can read its [`LOOK`] there.
const SETTINGS: &str = "XDG_CONFIG_DIRS";
/// KDE's colors, fonts and icons. Without it, a program is light on a dark desktop.
const LOOK: &str = "kdeglobals";
/// Where the one who starts a program keeps things, if it isn't at the usual places in `HOME`. A
/// program with a home of its own has the usual places in there.
const PLACES: [&str; 4] = [
    "XDG_CONFIG_HOME",
    "XDG_CACHE_HOME",
    "XDG_DATA_HOME",
    "XDG_STATE_HOME",
];

/// How many frames such a program can take in all: a quarter of what there is, or half if the
/// user installed it. A browser needs that.
fn limit_of_unknown(is_hatpak: bool) -> Result<u64, i32> {
    let usage = heap::pool().ok_or(ENOSYS)?.usage().map_err(number_of)?;
    Ok(usage.total / if is_hatpak { 2 } else { 4 })
}

/// Whether a program came with the system. This is about where it is, not what it's
/// called, so a download that has the name of another program gets nothing from that.
pub(crate) fn is_installed(name: &Name) -> bool {
    name.get().starts_with(PROGRAMS)
}

/// Comes before what a file is, on the start page.
const FILE: &str = "fd:";
/// Comes before the numbers of a program and its group, for what can end that program.
const END: &str = "end:";
/// Names what else belongs to the file before.
const MORE: &str = "fd+";

struct Child {
    name: String,
    process: i32,
    group: i32,
    /// In milliseconds since boot.
    started: u64,
    /// What it was started with, each with a zero at the end.
    arguments: Vec<u8>,
    thread: u64,
    /// The number of its account in the pool.
    account: u64,
    /// Its ends of pipes.
    ends: Vec<(Rc<Pipe>, Side, u8)>,
    has_terminal: bool,
    /// The directory of its own.
    directory: Option<Name>,
    /// What it has of files that weren't there. Those names are only good while someone has
    /// them open.
    names: Vec<ServedFile>,
    /// For a shell that this program started for a terminal: the process of that one.
    terminal: Option<i32>,
    /// How it ended, as `waitpid` says it.
    result: Option<i32>,
    /// How long CPUs worked for it, in microseconds. This is only known when it ended.
    cpu_time: u64,
}

static CHILDREN: Local<Vec<Child>> = Local::new(Vec::new());
/// How long CPUs worked for all children that someone waited for, in microseconds. What
/// those started themselves isn't included, because nobody tells.
static WAITED_FOR: AtomicU64 = AtomicU64::new(0);
static NEXT: Local<i32> = Local::new(OWN_GROUP + 1);
/// Programs that were started last, by the number of their file.
static CACHE: Local<Vec<(u64, Rc<Vec<u8>>)>> = Local::new(Vec::new());
const CACHED: usize = 3;

// Files that programs get from others.

fn rights_of(open: &Open) -> u8 {
    (if open.can_read { rights::READ } else { 0 })
        | (if open.can_write { rights::WRITE } else { 0 })
}

/// What to call an open file, and the handles that go with it. Those that are only for
/// the other program are deleted after it got them.
struct Lent {
    kind: String,
    handles: Vec<u64>,
    is_only_lent: bool,
    end: Option<(Rc<Pipe>, Side, u8)>,
}

fn lend(open: &Open) -> Result<Lent, i32> {
    let mut lent = Lent {
        kind: String::new(),
        handles: Vec::new(),
        is_only_lent: false,
        end: None,
    };
    match &open.what {
        // The other one only knows one terminal, which is this.
        What::Terminal | What::Shell(_) => lent.kind.push('t'),
        What::Null => lent.kind.push('n'),
        What::Random => lent.kind.push('d'),
        What::Pipe(end) => {
            let (handles, bit) = end.share().map_err(|why| why as i32)?;
            let side = match end.side {
                Side::Read => 'r',
                Side::Write => 'w',
            };
            lent.kind = alloc::format!("{side}{bit}");
            lent.handles.extend(handles);
            lent.end = Some((end.pipe.clone(), end.side, bit));
        }
        What::Served(file) => {
            let position = open.position.get() as u64;
            let grant = service::with(|files| {
                let status = files.status(file.0, b"")?;
                Ok((files.share(file.0, rights_of(open))?, status.size))
            });
            let (grant, size) = grant.map_err(|why| why as i32)?;
            // Both write there now, but only the file itself is shared. This way,
            // nobody writes over what the other one wrote.
            if open.can_write && !open.can_read && position == size {
                open.appends.set(true);
            }
            let kind = if open.appends.get() { 'a' } else { 'f' };
            lent.kind = alloc::format!("{kind}{position}");
            lent.handles.push(grant.0);
            lent.is_only_lent = true;
        }
        // Those exist only in here.
        _ => return Err(EINVAL),
    }
    Ok(lent)
}

/// Opens what the program that started this one passed on. Without that, there is only
/// the terminal.
pub fn take_files() -> Result<bool, Error> {
    let mut any = false;
    let mut all = start::page().capabilities().peekable();
    while let Some((name, handle)) = all.next() {
        let Some((numbers, kind)) = name
            .strip_prefix(FILE)
            .and_then(|name| name.split_once(':'))
        else {
            continue;
        };
        any = true;
        let mut handles = [handle; HANDLES];
        for place in &mut handles[1..] {
            if let Some((_, handle)) = all.next_if(|(name, _)| *name == MORE) {
                *place = handle;
            }
        }
        let (kind, number) = kind.split_at_checked(1).ok_or(Error::BadArgument)?;
        let number: u64 = number.parse().unwrap_or(0);
        let bit = number.min(63) as u8;
        let open = match kind {
            "t" => Open::new(What::Terminal, true, true),
            "n" => Open::new(What::Null, true, true),
            "d" => Open::new(What::Random, true, true),
            "r" => Open::new(
                What::Pipe(End::adopt(Side::Read, bit, handles)?),
                true,
                false,
            ),
            "w" => Open::new(
                What::Pipe(End::adopt(Side::Write, bit, handles)?),
                false,
                true,
            ),
            _ => {
                let failed = |_| Error::Disconnected;
                let file = service::open_grant(Endpoint(handle)).map_err(failed)?;
                let status = service::with(|files| files.status(file, b"")).map_err(failed)?;
                let allows = |right| status.rights & right != 0;
                let open = Open::new(
                    What::Served(ServedFile(file)),
                    allows(rights::READ),
                    allows(rights::WRITE),
                );
                open.position.set(number as usize);
                open.appends.set(kind == "a");
                open
            }
        };
        let open = Rc::new(open);
        for number in numbers.split(',').filter_map(|number| number.parse().ok()) {
            descriptors::put(number, open.clone());
        }
    }
    Ok(any)
}

// Starting programs.

/// What the actions of `posix_spawn_file_actions_t` do.
enum Action {
    Open(i32, Vec<u8>, i32),
    Copy(i32, i32),
    Close(i32),
    Directory(Vec<u8>),
}

/// `posix_spawn_file_actions_t`.
#[repr(C)]
pub(crate) struct Actions {
    unused: [i32; 2],
    list: *mut Vec<Action>,
    rest: [i32; 16],
}

/// `posix_spawnattr_t`.
#[repr(C)]
pub(crate) struct Attributes {
    flags: i32,
    group: i32,
    default: [u64; 16],
    mask: [u64; 16],
    rest: [u64; 9],
}

const _: () = assert!(size_of::<Actions>() == 80);
const _: () = assert!(size_of::<Attributes>() == 336);

type Files = Vec<(i32, Rc<Open>)>;

/// The open files that a new program gets, and its current directory.
fn files_after(actions: &[Action]) -> Result<(Files, Name), i32> {
    let mut directory = Name::current();
    let mut files: Files = Vec::new();
    for number in 0..3 {
        if let Ok(open) = descriptors::get(number) {
            files.push((number, open));
        }
    }
    let put = |files: &mut Files, number, open| {
        files.retain(|(other, _)| *other != number);
        files.push((number, open));
    };
    for action in actions {
        match action {
            Action::Open(number, path, flags) => {
                let name = directory.join(path).map_err(|why| why as i32)?;
                let opened = descriptors::open_path(name, *flags).map_err(|why| why as i32)?;
                let open = descriptors::get(opened).map_err(|why| why as i32)?;
                descriptors::close(opened);
                put(&mut files, *number, open);
            }
            Action::Copy(from, to) => {
                let own = files.iter().find(|(number, _)| number == from);
                let open = match own {
                    Some((_, open)) => open.clone(),
                    None => descriptors::get(*from).map_err(|_| EBADF)?,
                };
                put(&mut files, *to, open);
            }
            Action::Close(number) => files.retain(|(other, _)| other != number),
            Action::Directory(path) => {
                directory = directory.join(path).map_err(|why| why as i32)?;
                let status = crate::status::status_of(&directory);
                if !status.map_err(|why| why as i32)?.is_directory() {
                    return Err(Failure::NotDirectory as i32);
                }
            }
        }
    }
    Ok((files, directory))
}

fn read_all(name: &Name) -> Result<(u64, Rc<Vec<u8>>), i32> {
    let fail = |why: Failure| why as i32;
    let Some(Kind::Served(at, rest)) = files::find(name).map_err(fail)? else {
        return Err(Failure::NotFound as i32);
    };
    let status = service::with(|files| files.status(at, rest.get())).map_err(fail)?;
    if status.is_directory {
        return Err(EACCES);
    }
    let cached = CACHE.with(|cache| {
        let place = cache
            .iter()
            .position(|(number, _)| *number == status.number)?;
        // The last one goes first.
        let found = cache.remove(place);
        cache.push(found.clone());
        Some(found)
    });
    // Only what nobody can change stays the same.
    if status.rights & rights::WRITE == 0
        && let Some(found) = cached
    {
        return Ok(found);
    }
    if !is_installed(name) && status.size > limit_of_unknown(false)? * FRAME_SIZE {
        return Err(ENOMEM);
    }
    let size = status.size as usize;
    let mut bytes = Vec::new();
    bytes.try_reserve_exact(size).map_err(|_| ENOMEM)?;
    bytes.resize(size, 0);
    let file = service::with(|files| files.open(at, rest.get(), flags::READ)).map_err(fail)?;
    let mut done = 0;
    let result = loop {
        let read =
            |files: &mut rt::files::Services| files.read(file, done as u64, &mut bytes[done..]);
        match service::with(read) {
            Ok(0) => break Ok(()),
            Ok(count) => done += count,
            Err(why) => break Err(why as i32),
        }
    };
    service::close(file);
    result?;
    bytes.truncate(done);
    let new = (status.number, Rc::new(bytes));
    if status.rights & rights::WRITE == 0 && is_installed(name) {
        CACHE.with(|cache| {
            if cache.len() == CACHED {
                cache.remove(0);
            }
            cache.push(new.clone());
        });
    }
    Ok(new)
}

/// What an installed program needs. A file with that name anywhere else means nothing,
/// because whoever made the program could have written it.
fn needs_of(name: &Name) -> Result<Rc<Vec<u8>>, i32> {
    let program = name.get().strip_prefix(PROGRAMS).ok_or(EACCES)?;
    let path = [NEEDS, program, rt::shell::NEEDS.as_bytes()].concat();
    let path = Name::new(&path).map_err(|why| why as i32)?;
    read_all(&path).map(|(_, text)| text).map_err(|_| EACCES)
}

/// Whether this program can start others at all.
pub fn can_start() -> bool {
    // From the top, since the current directory can be anywhere.
    let programs = Name::TOP.join(PROGRAMS);
    heap::pool().is_some() && programs.is_ok_and(|name| matches!(files::find(&name), Ok(Some(_))))
}

/// Ends whatever runs with this account.
fn end_account(number: u64) {
    if let Some(pool) = heap::pool() {
        // What others still use goes back when they are done.
        let _ = pool.end(number);
    }
}

struct Command<'a> {
    name: Name,
    arguments: Vec<String>,
    environment: Vec<&'a str>,
    files: Files,
    directory: Name,
    /// None for that of this program, and 0 for a new one.
    group: Option<i32>,
    /// Only if this program or a script that led to it isn't installed.
    unknown: Option<Unknown>,
    /// For a shell: the terminal it's in, and that one's process, unless that's this program. Any
    /// other program gets the terminal of this one.
    terminal: Option<(u64, Option<i32>)>,
    /// A file that the user opened with this program, and what it may do with that. What else is
    /// in the arguments is only for programs of the system.
    opened: Option<(Name, u8)>,
}

/// What a program gets that Minux knows nothing about, besides [`UNKNOWN`].
struct Unknown {
    /// The file that someone started, which can be a script.
    first: Name,
    identity: Identity,
    /// The scripts that led to it, to read.
    scripts: Vec<Name>,
    /// A directory of its own.
    directory: Option<Name>,
    /// Only if it was installed.
    hatpak: Option<Hatpak>,
}

impl Command<'_> {
    fn own_directory(&self) -> Option<&Name> {
        self.unknown.as_ref()?.directory.as_ref()
    }
}

/// Follows `#!` to the program that a script is for. A script can choose any program and
/// an argument for it, so it must not get more this way than it has itself.
/// The program of another name that these needs are for, if they say one. Each name has only its
/// own needs then.
fn shared_program(name: &Name) -> Option<Rc<Vec<u8>>> {
    let text = needs_of(name).ok()?;
    let program = Needs::parse(str::from_utf8(&text).ok()?).ok()?.program?;
    let path = Name::TOP
        .join(PROGRAMS)
        .ok()?
        .join(program.as_bytes())
        .ok()?;
    is_installed(&path)
        .then(|| read_all(&path).ok())?
        .map(|(_, file)| file)
}

/// The file of a program.
enum Program {
    Read(Rc<Vec<u8>>),
    /// Only its start, and the rest goes straight to where the program runs. For large ones that
    /// nobody starts often enough to keep them in memory.
    Open {
        file: rt::files::Open,
        start: Vec<u8>,
        size: u64,
    },
}

impl Program {
    /// How much of a file to read for its headers.
    const START: u64 = 4096;

    fn open(name: &Name) -> Result<Self, i32> {
        let fail = |why: Failure| why as i32;
        let Some(Kind::Served(at, rest)) = files::find(name).map_err(fail)? else {
            return Err(Failure::NotFound as i32);
        };
        let file = service::with(|files| files.open(at, rest.get(), flags::READ)).map_err(fail)?;
        // From here on, dropping this closes the file.
        let mut program = Self::Open {
            file,
            start: Vec::new(),
            size: 0,
        };
        if let Self::Open { start, size, .. } = &mut program {
            let status = service::with(|files| files.status(file, b"")).map_err(fail)?;
            if status.is_directory {
                return Err(EACCES);
            }
            *size = status.size;
            start.resize(status.size.min(Self::START) as usize, 0);
            let count = service::with(|files| files.read(file, 0, start)).map_err(fail)?;
            start.truncate(count);
        }
        Ok(program)
    }

    fn elf(&self) -> Result<Elf<'_>, i32> {
        match self {
            Self::Read(file) => Elf::parse(file),
            Self::Open { start, size, .. } => Elf::parse_start(start, *size),
        }
        .map_err(|_| ENOEXEC)
    }

    fn load(&self, supply: &Supply) -> Result<loader::Child, i32> {
        let (space, _) = heap::source();
        let mut problem = ENOEXEC;
        let loaded = loader::Child::load_from(space, supply, &self.elf()?, |offset, to| {
            match self {
                Self::Read(file) => to.copy_from_slice(&file[offset as usize..][..to.len()]),
                Self::Open { file, .. } => {
                    match service::with(|files| files.read(*file, offset, to)) {
                        Ok(count) if count == to.len() => {}
                        // Someone made it shorter.
                        Ok(_) => return Err(LoadError::Unreadable),
                        Err(why) => {
                            problem = why as i32;
                            return Err(LoadError::Unreadable);
                        }
                    }
                }
            }
            Ok(())
        });
        loaded.map_err(|error| match error {
            LoadError::BadProgram => ENOEXEC,
            LoadError::Unreadable => problem,
            LoadError::Kernel(error) => number_of(error),
        })
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        if let Self::Open { file, .. } = self {
            service::close(*file);
        }
    }
}

fn find_program(command: &mut Command) -> Result<Program, i32> {
    const MARK: &[u8] = b"#!";
    let first = command.name;
    if let Some(hatpak) = Hatpak::find(&first, || Ok(read_all(&first)?.1))? {
        let file = Program::open(&hatpak.program)?;
        command.name = hatpak.program;
        command.unknown = Some(Unknown {
            first,
            identity: hatpak.identity.clone(),
            scripts: Vec::new(),
            directory: downloads::directory_for(&first, hatpak.identity.clone()),
            hatpak: Some(hatpak),
        });
        return Ok(file);
    }
    let mut scripts = Vec::new();
    let mut is_known = is_installed(&command.name);
    let mut identity = Identity::default();
    let mut file = read_all(&command.name)
        .map(|(_, file)| file)
        .or_else(|error| shared_program(&first).ok_or(error))?;
    // An update of the system can change the others, and nobody else can.
    if !is_known {
        identity.add(&file);
    }
    // The program can be a script too, but that must end somewhere.
    for _ in 0..4 {
        let Some(line) = file.strip_prefix(MARK) else {
            break;
        };
        let line = line.split(|byte| *byte == b'\n').next().unwrap_or(line);
        let line = str::from_utf8(line).map_err(|_| EILSEQ)?.trim();
        let (program, argument) = line.split_once(' ').unwrap_or((line, ""));
        let script = [b"/", command.name.get()].concat();
        scripts.push(command.name);
        let script = String::from_utf8(script).map_err(|_| EILSEQ)?;
        command.name = Name::new(program.as_bytes()).map_err(|why| why as i32)?;
        let words = [program, argument.trim(), &script];
        let words = words.into_iter().filter(|word| !word.is_empty());
        let old = command.arguments.len().min(1);
        command.arguments.splice(..old, words.map(String::from));
        file = read_all(&command.name)?.1;
        if !is_installed(&command.name) {
            is_known = false;
            identity.add(&file);
        }
    }
    command.unknown = (!is_known).then(|| Unknown {
        first,
        identity: identity.clone(),
        scripts,
        directory: downloads::directory_for(&first, identity),
        hatpak: None,
    });
    Ok(Program::Read(file))
}

/// What a program asks for that didn't come with the system, in the file beside it. That is
/// a text, and what [`Needs::for_download`] leaves of it.
fn asked_by(command: &Command, unknown: &Unknown) -> Rc<Vec<u8>> {
    let nothing = || Rc::new(Vec::from(UNKNOWN));
    let path = match &unknown.hatpak {
        Some(hatpak) => Ok(hatpak.needs),
        None => {
            let path = [b"/", unknown.first.get(), rt::shell::NEEDS.as_bytes()].concat();
            Name::new(&path).map_err(|why| why as i32)
        }
    };
    let Ok(file) = path.and_then(|name| read_all(&name)) else {
        return nothing();
    };
    let text = str::from_utf8(&file.1).ok();
    match text
        .filter(|text| text.len() <= MAX_ASKED)
        .map(Needs::parse)
    {
        Some(Ok(_)) => file.1,
        problem => {
            let name = downloads::label(&unknown.first);
            let place = match problem {
                Some(Err(line)) => alloc::format!(" in line {line}"),
                _ => String::new(),
            };
            tell(
                command,
                &alloc::format!("{name}.needs has a mistake{place}, so it means nothing"),
            );
            nothing()
        }
    }
}

/// Says something about a program where that says what goes wrong, but only to people.
fn tell(command: &Command, text: &str) {
    let problems = command.files.iter().find(|(number, _)| *number == 2);
    if let Some((_, open)) = problems.filter(|(_, open)| descriptors::is_terminal(open)) {
        let _ = descriptors::write_to(open, alloc::format!("{text}\n").as_bytes());
    }
}

/// Lets a program ask the user for what it wants, once it needs that. `give` gets the name and
/// the handle of each way to ask.
fn offer_wants(
    command: &Command,
    unknown: &Unknown,
    needs: &Needs,
    supply: &Supply,
    mut give: impl FnMut(&str, u64) -> Result<(), i32>,
) -> Result<(), i32> {
    if needs.wants().next().is_none() {
        return Ok(());
    }
    let label = downloads::label(&unknown.first);
    let mut offered = Vec::new();
    for want in needs.wants() {
        // This program may not have it itself, or it isn't there. Nobody has to answer a
        // question about that.
        let (what, grant) = match want {
            Want::Network(network) => {
                let grant = grant_network(network, &command.arguments, supply);
                (wants::NETWORK.into(), grant.unwrap_or(None))
            }
            // One that is only for this program. Without a card for that, there is none.
            Want::Gpu => {
                let own = start::capability(GPU).ok();
                let grant = own.and_then(|own| gpu3d::for_download(Endpoint(own)).ok());
                (wants::GPU.into(), grant)
            }
            Want::Directory { path, only_read } => match share_own(path, only_read) {
                Some((path, grant)) => (path, Some(grant.0)),
                None => continue,
            },
        };
        offered.extend(grant.map(|grant| (alloc::format!("{want}\n"), what, grant)));
    }
    let id = unknown.identity.text();
    let path = match &unknown.hatpak {
        Some(hatpak) => hatpak.origin.clone(),
        None => path_for_people(&unknown.first),
    };
    let mut text = alloc::format!("id {id}\nname {label}\npath {path}\n");
    text.extend(offered.iter().map(|(want, ..)| want.as_str()));
    let handles: Vec<u64> = offered.iter().map(|(.., grant)| *grant).collect();
    let asker = match handles.is_empty() {
        true => None,
        false => wants::offer(&text, &handles, supply),
    };
    for handle in handles {
        let _ = delete(handle);
    }
    let Some(asker) = asker else {
        if start::capability(PERMISSIONS).is_err() {
            let text = alloc::format!("{label} gets nothing extra: nothing here can ask you");
            tell(command, &text);
        }
        return Ok(());
    };
    let mut result = Ok(());
    for (number, (_, what, _)) in offered.iter().enumerate() {
        let name = wants::name_for(number, &label, what);
        result = result.and_then(|()| give(&name, asker));
    }
    let _ = delete(asker);
    result
}

/// A path as one line, from the user's own directory if it's in there. Only the end of a
/// long one counts.
fn path_for_people(name: &Name) -> String {
    const MOST: usize = 200;
    let home = downloads::home().and_then(|home| Name::new(home.to_bytes()).ok());
    let path = match home.as_ref().and_then(|home| name.inside(home)) {
        Some(rest) => [b"~/", rest].concat(),
        None => [b"/", name.get()].concat(),
    };
    let path = String::from_utf8_lossy(&path);
    let skipped = path.chars().count().saturating_sub(MOST);
    let clean = |c: char| if c.is_control() { '?' } else { c };
    path.chars().skip(skipped).map(clean).collect()
}

fn spawn(mut command: Command) -> Result<i32, i32> {
    let file = find_program(&mut command)?;
    let mut own = None;
    let result = spawn_file(&command, &file, &mut own);
    if let (Ok(process), Some(endpoint)) = (result, own) {
        let shell = start_shell(&command, endpoint, process);
        let _ = delete(endpoint);
        if let Err(error) = shell {
            let _ = signal(process, signals::SIGKILL);
            return Err(error);
        }
    }
    if let (Err(_), Some(directory)) = (&result, command.own_directory()) {
        downloads::tidy(directory);
    }
    result
}

/// Starts the shell for a terminal that just started. Its environment is the terminal's.
fn start_shell(terminal: &Command, endpoint: u64, process: i32) -> Result<(), i32> {
    let mut environment = terminal.environment.iter();
    let path = environment.find_map(|text| text.strip_prefix("SHELL="));
    let path = path.ok_or(ENOENT)?;
    spawn(Command {
        name: Name::new(path.as_bytes()).map_err(|why| why as i32)?,
        arguments: Vec::from([String::from(path)]),
        environment: terminal.environment.clone(),
        files: Vec::new(),
        directory: terminal.directory,
        group: Some(0),
        unknown: None,
        terminal: Some((endpoint, Some(process))),
        opened: None,
    })
    .map(|_| ())
}

/// If the program is a terminal, `for_shell` gets the endpoint for its shell.
fn spawn_file(command: &Command, file: &Program, for_shell: &mut Option<u64>) -> Result<i32, i32> {
    let text = match &command.unknown {
        None => needs_of(&command.name)?,
        Some(unknown) => asked_by(command, unknown),
    };
    let needs = str::from_utf8(&text)
        .ok()
        .and_then(|text| Needs::parse(text).ok());
    let mut needs = needs.ok_or(ENOEXEC)?;
    let own = loader::frames_for(&file.elf()?);
    // Some more is for the grant of the network, and for the piece that comes with it.
    let own = own + 8 + USABLE;
    let pool = heap::pool().ok_or(ENOSYS)?;
    let limit = match &command.unknown {
        None => needs.memory.unwrap_or(0).saturating_add(own),
        Some(unknown) => limit_of_unknown(unknown.hatpak.is_some())?,
    };
    if own > limit {
        return Err(ENOMEM);
    }
    if command.unknown.is_some() {
        needs = needs.for_download();
    }
    let opened = pool.open(limit).map_err(number_of)?;
    // Everything that it has comes from there, and goes back when it ends.
    let supply = Supply::new(opened.account);
    let (mut ends, mut names) = (Vec::new(), Vec::new());
    let process = NEXT.with(|next| {
        *next = next.checked_add(1).unwrap_or(OWN_GROUP + 2);
        *next - 1
    });
    let group = match command.group {
        None => OWN_GROUP,
        Some(0) => process,
        Some(group) => group,
    };
    let mut lists = (&mut ends, &mut names, for_shell);
    let started = start_in(&supply, file, &needs, command, (process, group), &mut lists);
    drop(supply);
    let _ = delete(opened.account.0);
    match started {
        Ok((thread, has_terminal)) => Ok(CHILDREN.with(|children| {
            children.push(Child {
                name: name_of(command).into(),
                process,
                group,
                started: rt::clock(),
                arguments: in_one(command.arguments.iter().map(String::as_bytes)),
                thread,
                account: opened.number,
                ends,
                has_terminal,
                directory: command.own_directory().copied(),
                names,
                terminal: command.terminal.and_then(|(_, process)| process),
                result: None,
                cpu_time: 0,
            });
            process
        })),
        Err(error) => {
            release(&ends);
            end_account(opened.number);
            Err(error)
        }
    }
}

/// What [`start_program`] gives a program besides its name.
#[derive(Clone, Copy)]
pub enum With<'a> {
    Nothing,
    /// A name and a grant for it. That's the program's only argument, and it gets as much of it as
    /// its needs say for an argument.
    File(&'a str, Endpoint),
    /// The path where it starts. It gets no right to that.
    Directory(&'a str),
    /// The path of a directory as its only argument. It gets no right to that either, so its needs
    /// must have it.
    Shown(&'a str),
}

/// Why [`start_program`] started nothing.
pub enum NotStarted {
    /// No installed program with a window has this name.
    Unknown,
    /// Its needs don't say that it opens files, or give it files of the directory it starts in, or
    /// don't have the directory that it should show.
    TakesNoFile,
    /// The number is an error of C.
    Failed(i32),
}

/// Starts an installed program that opens windows, for someone who only knows its name. It
/// has no terminal. `more` is for its environment, as `NAME=value`. Programs of
/// the system come before those that the user installed.
pub fn start_program(name: &str, more: &[String], with: With) -> Result<(), NotStarted> {
    let _lock = hold();
    let path = [b"/", PROGRAMS, name.as_bytes()].concat();
    let path = Name::new(&path).map_err(|_| NotStarted::Unknown)?;
    let (path, text) = match needs_of(&path) {
        Ok(text) => (path, text),
        Err(_) => installed(name).ok_or(NotStarted::Unknown)?,
    };
    let needs = str::from_utf8(&text).ok().map(Needs::parse);
    let Some(Ok(needs)) = needs.filter(|needs| matches!(needs, Ok(needs) if needs.window)) else {
        return Err(NotStarted::Unknown);
    };
    let mut directory = Name::current();
    if let With::Directory(path) = with {
        directory = Name::new(path.as_bytes()).map_err(|why| NotStarted::Failed(why as i32))?;
        // Whoever asked may not have this directory, so the program must not get it that way.
        let mut takes = false;
        needs.files_in(&[name], |_, _| takes = true);
        if takes {
            return Err(NotStarted::TakesNoFile);
        }
    }
    if let With::Shown(path) = with {
        // Arguments can give a program more, and whoever asked may not have this directory.
        let mut takes = false;
        needs.files_in(&[name, path], |_, _| takes = true);
        if takes || !has_directory(&needs, path) {
            return Err(NotStarted::TakesNoFile);
        }
    }
    // The same place as for files from the picker.
    let file = match with {
        With::File(name, grant) => Some((alloc::format!("/picked/given/{name}"), grant)),
        _ => None,
    };
    let mut arguments = Vec::from([String::from(name)]);
    arguments.extend(file.iter().map(|(path, _)| path.clone()));
    if let With::Shown(path) = with {
        arguments.push(path.into());
    }
    let mut opened = None;
    if file.is_some() {
        let words: Vec<_> = arguments.iter().map(String::as_str).collect();
        needs.files_in(&words, |word, mode| {
            let rights = match mode {
                Mode::Read => rights::READ,
                Mode::Write => CHANGE,
                _ => return,
            };
            opened = Name::new(word.as_bytes()).ok().map(|name| (name, rights));
        });
        if opened.is_none() {
            return Err(NotStarted::TakesNoFile);
        }
    }
    let nothing = Rc::new(Open::new(What::Null, true, true));
    let environment = start::page().environment();
    let command = Command {
        name: path,
        arguments,
        environment: environment
            .filter_map(|text| text.to_str().ok())
            .chain(more.iter().map(String::as_str))
            .collect(),
        files: (0..3).map(|number| (number, nothing.clone())).collect(),
        directory,
        group: Some(0),
        unknown: None,
        terminal: None,
        opened,
    };
    if let Some((path, grant)) = &file {
        files::mount_again(path, *grant).map_err(|why| NotStarted::Failed(why as i32))?;
    }
    let result = spawn(command);
    // The program has its own capability by now.
    if let Some((path, _)) = &file {
        files::unmount(path);
    }
    result.map(|_| ()).map_err(NotStarted::Failed)
}

/// Whether a line of these needs has this directory. A line for the user's own doesn't have the
/// hidden ones in there.
fn has_directory(needs: &Needs, path: &str) -> bool {
    let Ok(wanted) = Name::new(path.as_bytes()) else {
        return false;
    };
    let home = downloads::home().and_then(|home| Name::new(home.to_bytes()).ok());
    needs.only().any(|only| {
        let place = match only.path.strip_prefix('~') {
            Some(rest) => home.and_then(|home| {
                let path = [b"/", home.get(), rest.as_bytes()].concat();
                Name::new(&path).ok()
            }),
            None => Name::new(only.path.as_bytes()).ok(),
        };
        place.is_some_and(|place| {
            let rest = wanted.inside(&place);
            wanted.get() == place.get()
                || rest.is_some_and(|rest| only.path != "~" || !rest.starts_with(b"."))
        })
    })
}

/// Starts a command of the system that works in the background, where nobody reads what it says.
pub fn start_command(name: &str, arguments: &[&str]) -> Result<(), i32> {
    let _lock = hold();
    let path = [b"/", PROGRAMS, name.as_bytes()].concat();
    let nothing = Rc::new(Open::new(What::Null, true, true));
    let environment = start::page().environment();
    let command = Command {
        name: Name::new(&path).map_err(|why| why as i32)?,
        arguments: [name]
            .iter()
            .chain(arguments)
            .map(|word| String::from(*word))
            .collect(),
        environment: environment.filter_map(|text| text.to_str().ok()).collect(),
        files: (0..3).map(|number| (number, nothing.clone())).collect(),
        directory: Name::current(),
        group: Some(0),
        unknown: None,
        terminal: None,
        opened: None,
    };
    spawn(command).map(|_| ())
}

/// A program that `hatpak` installed, and what it says that it needs.
fn installed(name: &str) -> Option<(Name, Rc<Vec<u8>>)> {
    Hatpak::paths(name).find_map(|path| {
        let hatpak = Hatpak::find(&path, || Ok(read_all(&path)?.1)).ok()??;
        Some((path, read_all(&hatpak.needs).ok()?.1))
    })
}

/// Gets news when a program that this one started ended, for a service that waits for
/// calls too. Then it should call [`forget_ended`].
pub fn ended() -> Result<Notification, Error> {
    news::notification()
}

/// Takes back what programs had that ended by now, and says their names and how they
/// ended, like `waitpid` does.
pub fn forget_ended(mut tell: impl FnMut(&str, i32)) {
    let _lock = hold();
    look();
    let ended: Vec<Child> = CHILDREN.with(|children| {
        children
            .extract_if(.., |child| child.result.is_some())
            .collect()
    });
    for child in ended {
        tell(&child.name, child.result.unwrap_or(0));
    }
}

fn release(ends: &[(Rc<Pipe>, Side, u8)]) {
    for (pipe, side, bit) in ends {
        pipe.release(*side, *bit);
    }
}

/// As an error of C.
fn number_of(error: Error) -> i32 {
    match error {
        Error::OutOfMemory => ENOMEM,
        Error::TooLong => E2BIG,
        Error::Disconnected => Failure::Broken as i32,
        _ => Failure::TryAgain as i32,
    }
}

/// The one that programs with a window get.
static COMPOSITOR_TO_SHARE: Local<Option<Endpoint>> = Local::new(None);

/// Hands this compositor to the programs that this one starts. Without a call, that's the
/// one on its start page.
pub fn share_compositor(compositor: Endpoint) {
    COMPOSITOR_TO_SHARE.with(|shared| *shared = Some(compositor));
}

fn compositor() -> Option<u64> {
    let shared = COMPOSITOR_TO_SHARE.with(|shared| *shared);
    let shared = shared.map(|Endpoint(handle)| handle);
    shared.or_else(|| start::capability(COMPOSITOR).ok())
}

/// The one that programs whose needs say `launcher` get.
static LAUNCHER_TO_SHARE: Local<Option<Endpoint>> = Local::new(None);

/// Hands this launcher to the programs that this one starts. Without a call, none gets one.
pub fn share_launcher(launcher: Endpoint) {
    LAUNCHER_TO_SHARE.with(|shared| *shared = Some(launcher));
}

/// What `pstree` calls a program.
fn name_of<'a>(command: &'a Command) -> &'a str {
    base_name(command.arguments.first().map_or("", String::as_str))
}

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A page for [`Programs`](rt::services::Programs), in the memory of the new program. That
/// one is the last on it.
fn names_of_programs(command: &Command, supply: &Supply) -> Result<u64, Error> {
    let own = start::page().arguments().next();
    let own = own.and_then(|name| name.to_str().ok()).unwrap_or("");
    let mut names = Vec::from([String::from(own)]);
    CHILDREN.with(|children| {
        let running = children.iter().filter(|child| child.result.is_none());
        names.extend(running.map(|child| child.name.clone()));
    });
    names.push(name_of(command).into());
    let mut text = String::new();
    for name in &names {
        // A line has only one name, whatever is in that.
        let line: String = name.chars().filter(|c| !c.is_control()).take(32).collect();
        // The page has to end with a zero.
        if text.len() + line.len() + 2 > FRAME_SIZE as usize {
            break;
        }
        text += &line;
        text.push('\n');
    }
    let page = make(supply, kind::FRAME)?;
    loader::fill(heap::source().0, page, 0, text.as_bytes())?;
    Ok(page)
}

/// The ends of pipes and the files that a new program has, and the endpoint for the shell if
/// it's a terminal.
type Lists<'a> = (
    &'a mut Vec<(Rc<Pipe>, Side, u8)>,
    &'a mut Vec<ServedFile>,
    &'a mut Option<u64>,
);

/// What a shell gets from the one that starts it, besides all directories. It may hand these
/// on, as its commands need them.
const FOR_SHELLS: [&str; 12] = [
    ACCOUNTS,
    SERVICES,
    RESTART,
    STOP,
    POWER,
    NETWORK,
    SOUND,
    PICKER,
    GPU,
    PERMISSIONS,
    SYSTEM,
    HATPAKS,
];

/// Loads and starts a program. Returns its thread, and whether it has the terminal.
fn start_in(
    supply: &Supply,
    file: &Program,
    needs: &Needs,
    command: &Command,
    (process, group): (i32, i32),
    (ends, names, own): &mut Lists,
) -> Result<(u64, bool), i32> {
    let (space, _) = heap::source();
    let child = file.load(supply)?;
    let mut page = Builder::new();
    let mut fits = Ok(());
    for argument in &command.arguments {
        fits = fits.and(page.argument(argument));
    }
    let current = [b"/", command.directory.get()].concat();
    let current = str::from_utf8(&current).map_err(|_| EILSEQ)?;
    let variables = command
        .environment
        .iter()
        .filter_map(|text| text.split_once('='));
    let home = match command.own_directory() {
        Some(name) => {
            let path = [b"/", name.get()].concat();
            Some(String::from_utf8(path).map_err(|_| EILSEQ)?)
        }
        None => None,
    };
    let hatpak = command
        .unknown
        .as_ref()
        .and_then(|unknown| unknown.hatpak.as_ref());
    let is_other = |name: &str| {
        name == "PWD"
            || name == USER_HOME
            || (name == "HOME" || PLACES.contains(&name)) && home.is_some()
            || name == DATA && hatpak.is_some()
    };
    for (name, value) in variables.filter(|(name, _)| !is_other(name)) {
        fits = fits.and(page.variable(name, value));
    }
    if let Some(home) = &home {
        fits = fits.and(page.variable("HOME", home));
    }
    if hatpak.is_some() {
        let own = [Hatpak::APP, "/share:/usr/share"].concat();
        fits = fits.and(page.variable(DATA, &own));
    }
    fits = fits.and(page.variable("PWD", current));
    if command.unknown.is_some()
        && needs.only().any(|only| only.path.starts_with('~'))
        && let Some(home) = downloads::home().and_then(|home| home.to_str().ok())
    {
        fits = fits.and(page.variable(USER_HOME, home));
    }
    let mut give = |name: &str, handle, rights| {
        let handle = child.grant(handle, rights, 0).map_err(number_of)?;
        fits = fits.and(page.capability(name, handle));
        Ok::<_, i32>(())
    };
    let mut has_terminal = false;
    match compositor() {
        Some(compositor) if needs.shell => {
            give(COMPOSITOR, compositor, rights::SEND | rights::GRANT)?;
        }
        Some(compositor) if needs.window => give(COMPOSITOR, compositor, rights::SEND)?,
        _ => {}
    }
    match command.terminal {
        Some((terminal, _)) => give(CONSOLE, terminal, rights::SEND)?,
        None if needs.console && !(needs.window && compositor().is_some()) => {
            if let Some(shared) = terminal::share(group) {
                let result = give(CONSOLE, shared, rights::SEND);
                let _ = delete(shared);
                result?;
                has_terminal = true;
            }
        }
        _ => {}
    }
    if needs.terminal {
        let endpoint = make(supply, kind::ENDPOINT).map_err(number_of)?;
        **own = Some(endpoint);
        give(CALLS, endpoint, rights::RECV)?;
        give(ENDPOINT, endpoint, rights::SEND | rights::GRANT)?;
    }
    if needs.shell {
        for (name, handle) in start::page().capabilities() {
            // A terminal like Konsole has two of some. The first one is for its shells.
            let is_first = start::capability(name) == Ok(handle);
            if name.starts_with('/') || is_first && FOR_SHELLS.contains(&name) {
                give(name, handle, rights::ALL)?;
            }
        }
    }
    give(SPACE, child.space, rights::WRITE)?;
    for (name, needed, rights) in [
        (SERVICES, needs.services, rights::READ),
        (RESTART, needs.restart, rights::SEND),
        (STOP, needs.stop, rights::SEND),
        (POWER, needs.power, rights::SEND),
        (ACCOUNTS, needs.accounts, rights::SEND),
        (SYSTEM, needs.system, rights::SEND),
        (HATPAKS, needs.hatpaks, rights::SEND),
    ] {
        // Without it, the program can say best what it misses.
        if needed && let Ok(handle) = start::capability(name) {
            give(name, handle, rights)?;
        }
    }
    if needs.log_out
        && !needs.accounts
        && let Ok(accounts) = start::capability(ACCOUNTS)
        && let Ok(only) = Accounts(Endpoint(accounts)).only_to_log_out()
    {
        let result = give(ACCOUNTS, only, rights::SEND);
        let _ = delete(only);
        result?;
    }
    if needs.programs {
        let page = names_of_programs(command, supply).map_err(number_of)?;
        let result = give(shell::PROGRAMS, page, rights::READ);
        let _ = delete(page);
        result?;
    }
    if needs.processes {
        let ends = needs.ends_processes;
        for page in list_processes(command, (process, group), ends, supply, &child)? {
            let result = give(shell::PROCESSES, page, rights::READ);
            let _ = delete(page);
            result?;
        }
    }
    if needs.end {
        for (process, group, account) in programs_in(&command.arguments)? {
            let ender = heap::pool().ok_or(ENOSYS)?.ender_of(account);
            // It can have ended by itself.
            let Ok(Ender(ender)) = ender else {
                continue;
            };
            let name = alloc::format!("{END}{process}:{group}");
            let result = give(&name, ender, rights::SEND);
            let _ = delete(ender);
            result?;
        }
    }
    if needs.memory.is_some() {
        let memory = supply.account.take(FOREVER).map_err(number_of)?;
        let result = give(MEMORY, memory, rights::WRITE);
        let _ = delete(memory);
        result?;
        // The rest comes when it asks.
        give(POOL, supply.account.0, rights::SEND)?;
    }
    if let Some(unknown) = &command.unknown {
        offer_wants(command, unknown, needs, supply, |name, asker| {
            give(name, asker, rights::SEND)
        })?;
    }
    // From here on, only what it gets without a question.
    let needs = match command.unknown {
        None => needs,
        Some(_) => &needs.without_wants(),
    };
    if let Some(grant) = grant_network(needs.network, &command.arguments, supply)? {
        let result = give(NETWORK, grant, rights::SEND);
        let _ = delete(grant);
        result?;
    }
    if needs.sound
        && let Ok(sound) = start::capability(SOUND)
    {
        give(SOUND, sound, rights::SEND)?;
    }
    if needs.gpu
        && let Ok(gpu) = start::capability(GPU)
    {
        give(GPU, gpu, rights::SEND)?;
    }
    // The portal on the bus asks the picker by this number.
    let mut number = None;
    if needs.picker
        && let Ok(picker) = start::capability(PICKER)
        // Without one, the program can say best what it misses.
        && let Ok((connection, its)) = picker::introduce(
            Endpoint(picker),
            &program_in(command),
            needs.picker_only_reads,
            supply,
        )
    {
        let name = match needs.picker_for_paths {
            true => PICKER_FOR_PATHS,
            false => PICKER,
        };
        let result = give(name, connection, rights::SEND);
        let _ = delete(connection);
        result?;
        number = Some(its);
    }
    let on_bus: Vec<_> = needs.names_on_bus().collect();
    let on_bus = on_bus.join("\n");
    // A shell gets what this one may do there, to hand on.
    if (needs.bus || needs.shell)
        && let Ok(own) = start::capability(BUS)
        // It can say best itself that it has none.
        && let Ok(connection) =
            bus::introduce(Endpoint(own), (!needs.shell).then_some(&*on_bus), number, supply)
    {
        let result = give(BUS, connection, rights::SEND | rights::GRANT);
        let _ = delete(connection);
        result?;
    }
    if needs.launcher
        && let Some(Endpoint(launcher)) = LAUNCHER_TO_SHARE.with(|shared| *shared)
    {
        give(LAUNCHER, launcher, rights::SEND)?;
    }
    for (name, needed, purpose) in [
        (PERMISSIONS, needs.permissions, permissions::TO_MANAGE),
        (CONFIRM, needs.confirm, permissions::TO_CONFIRM),
    ] {
        if needed
            && let Ok(service) = start::capability(PERMISSIONS)
            && let Ok(connection) = permissions::connect(Endpoint(service), purpose, supply)
        {
            let result = give(name, connection, rights::SEND);
            let _ = delete(connection);
            result?;
        }
    }
    for (name, rights) in files_for(needs, command)? {
        // It may be gone by now.
        let grant = share_file(&name, rights);
        if let Some(grant) = grant.or_else(|| share_name(&name, rights, names)) {
            let path = match name.inside(&command.directory) {
                Some(rest) => [b"./", rest].concat(),
                None => [b"/", name.get()].concat(),
            };
            let result = str::from_utf8(&path).map_err(|_| EILSEQ);
            let result = result.and_then(|path| give(path, grant.0, rights::SEND));
            let _ = delete(grant.0);
            result?;
        }
    }
    if let (Some(name), Some(path)) = (command.own_directory(), &home)
        && let Some(grant) = share_directory(name)
    {
        let result = give(path, grant.0, rights::SEND);
        let _ = delete(grant.0);
        result?;
    }
    if let Some(unknown) = &command.unknown
        && let Some(hatpak) = &unknown.hatpak
        && let Some(grant) = share_file(&hatpak.files, rights::READ)
    {
        let result = give(Hatpak::APP, grant.0, rights::SEND);
        let _ = delete(grant.0);
        result?;
    }
    if hatpak.is_some() && needs.window {
        let mut settings = command
            .environment
            .iter()
            .filter_map(|text| text.split_once('='));
        let places = settings.find_map(|(name, places)| (name == SETTINGS).then_some(places));
        // What isn't in a home is the same for everyone, and it doesn't matter.
        for place in places
            .unwrap_or("")
            .split(':')
            .filter(|place| place.starts_with(rt::files::HOMES))
        {
            let path = alloc::format!("{place}/{LOOK}");
            let grant = Name::new(path.as_bytes()).ok();
            if let Some(grant) = grant.and_then(|name| share_file(&name, rights::READ)) {
                let result = give(&path, grant.0, rights::SEND);
                let _ = delete(grant.0);
                result?;
            }
        }
    }
    if needs.directory
        && let Some(grant) = share_directory(&command.directory)
    {
        let result = give(".", grant.0, rights::SEND);
        let _ = delete(grant.0);
        result?;
    }
    for only in needs.only() {
        // Without one, the program can say best what it misses.
        if let Some((path, grant)) = share_only(only) {
            let result = give(&path, grant.0, rights::SEND);
            let _ = delete(grant.0);
            result?;
        }
    }
    for path in needs.files() {
        if let Some((path, grant)) = share_own_file(path) {
            let result = give(&path, grant.0, rights::SEND);
            let _ = delete(grant.0);
            result?;
        }
    }
    let mut left = &command.files[..];
    while let Some(((number, open), rest)) = left.split_first() {
        let is_same = |(_, other): &(i32, Rc<Open>)| Rc::ptr_eq(open, other);
        let before = command.files.len() - left.len();
        left = rest;
        if command.files[..before].iter().any(is_same) {
            continue;
        }
        let mut lent = lend(open)?;
        ends.extend(lent.end.take());
        let mut name = alloc::format!("{FILE}{number}");
        for (number, _) in rest.iter().filter(|other| is_same(other)) {
            name += &alloc::format!(",{number}");
        }
        name += ":";
        name += &lent.kind;
        // A name needs a handle, and the space is always there.
        let mut result = match lent.handles.is_empty() {
            true => give(&name, child.space, rights::WRITE),
            false => Ok(()),
        };
        for (i, handle) in lent.handles.iter().enumerate() {
            let name = if i == 0 { &name } else { MORE };
            let rights = match lent.is_only_lent {
                true => rights::SEND,
                false => PIPE_RIGHTS[i],
            };
            result = result.and_then(|()| give(name, *handle, rights));
        }
        if lent.is_only_lent {
            for handle in lent.handles {
                let _ = delete(handle);
            }
        }
        result?;
    }
    fits.map_err(|Full| E2BIG)?;
    let start = || {
        child.describe(space, &page)?;
        let ended = copy(news::notification()?.0, rights::SEND, news::CHILD_ENDED)?;
        let watched = watch(child.thread, ended);
        delete(ended)?;
        watched?;
        child.start(0)?;
        child.forget_all_but_thread()
    };
    start().map_err(number_of)?;
    Ok((child.thread, has_terminal))
}

/// Texts one after another, each with a zero at the end.
fn in_one<'a>(texts: impl Iterator<Item = &'a [u8]>) -> Vec<u8> {
    texts
        .flat_map(|text| text.iter().copied().chain([0]))
        .collect()
}

/// Pages for the private `/proc` of a new program, and capabilities for what they say. In
/// there are this program, those that it started and that still run, and the new one.
fn list_processes(
    command: &Command,
    (process, group): (i32, i32),
    ends: bool,
    supply: &Supply,
    child: &loader::Child,
) -> Result<Vec<u64>, i32> {
    let pool = heap::pool().ok_or(ENOSYS)?;
    let give = |handle, rights| {
        let given = child.grant(handle, rights, 0).map_err(number_of);
        let _ = delete(handle);
        given
    };
    // Without one, the program just doesn't know how much memory that is.
    let viewer = |pool: Account, number| match pool.viewer_of(number) {
        Ok(Viewer(viewer)) => give(viewer, rights::SEND),
        Err(_) => Ok(NO_CAPABILITY),
    };
    let own = || start::page().arguments().map(CStr::to_bytes);
    let own_name = own().next().and_then(|name| str::from_utf8(name).ok());
    let mut entries = Vec::from([Entry {
        process: OWN_GROUP,
        group: OWN_GROUP,
        started: proc::started(),
        used: system::own_cpu_time(),
        thread: NO_CAPABILITY,
        viewer: viewer(pool, OWN)?,
        ender: NO_CAPABILITY,
        name: base_name(own_name.unwrap_or("")).into(),
        arguments: in_one(own()),
    }]);
    let running: Vec<_> = CHILDREN.with(|children| {
        let running = children.iter().filter(|child| child.result.is_none());
        let entry = |child: &Child| Entry {
            process: child.process,
            group: child.group,
            started: child.started,
            used: 0,
            thread: child.thread,
            viewer: NO_CAPABILITY,
            ender: NO_CAPABILITY,
            name: child.name.clone(),
            arguments: child.arguments.clone(),
        };
        running.map(|child| (entry(child), child.account)).collect()
    });
    if running.len() > MAX_GIVEN {
        return Err(E2BIG);
    }
    for (mut entry, account) in running {
        entry.used = cpu_time(entry.thread).unwrap_or(0);
        // It could wait for its end with that, but not cause it.
        entry.thread = child
            .grant(entry.thread, rights::READ, 0)
            .map_err(number_of)?;
        entry.viewer = viewer(pool, account)?;
        if ends && let Ok(Ender(ender)) = pool.ender_of(account) {
            entry.ender = give(ender, rights::SEND)?;
        }
        entries.push(entry);
    }
    entries.push(Entry {
        process,
        group,
        started: rt::clock(),
        used: 0,
        // It doesn't need one for itself.
        thread: NO_CAPABILITY,
        viewer: viewer(supply.account, OWN)?,
        ender: NO_CAPABILITY,
        name: name_of(command).into(),
        arguments: in_one(command.arguments.iter().map(String::as_bytes)),
    });
    proc::write_list(&entries, supply).map_err(number_of)
}

/// The programs that still run and whose numbers are in the arguments of a command, with
/// their groups and accounts. A number with a minus is a group, except in the first
/// argument, where it's a signal.
fn programs_in(arguments: &[String]) -> Result<Vec<(i32, i32, u64)>, i32> {
    let words = arguments.iter().skip(1).enumerate();
    let numbers = words.filter_map(|(place, word)| {
        let number: i32 = word.parse().ok()?;
        (number > 0 || place > 0).then_some(number)
    });
    let numbers: Vec<i32> = numbers.collect();
    let is_meant = |child: &&Child| {
        let mut all = numbers.iter();
        child.result.is_none()
            && all.any(|n| *n == child.process || n.checked_neg() == Some(child.group))
    };
    let all: Vec<_> = CHILDREN.with(|children| {
        let meant = children.iter().filter(is_meant);
        meant.map(|c| (c.process, c.group, c.account)).collect()
    });
    if all.len() > MAX_GIVEN {
        return Err(E2BIG);
    }
    Ok(all)
}

/// The name of its file, whatever its first argument says. A downloaded program can have the
/// name of any other, so that says what it is.
fn program_in(command: &Command) -> String {
    const DOWNLOAD: &str = " (download)";
    if let Some(unknown) = &command.unknown {
        let mut name = downloads::label(&unknown.first);
        name.truncate(picker::SHORT - DOWNLOAD.len());
        return name + DOWNLOAD;
    }
    let name = command.name.get();
    let start = name.iter().rposition(|byte| *byte == b'/');
    let name = str::from_utf8(&name[start.map_or(0, |at| at + 1)..]);
    name.unwrap_or("A program").into()
}

/// For the frames, the notifications and the one for the maker.
const PIPE_RIGHTS: [u8; HANDLES] = {
    const FRAME: u8 = rights::READ | rights::WRITE;
    const BOTH: u8 = rights::SEND | rights::RECV;
    [FRAME, FRAME, BOTH, BOTH, rights::SEND]
};

const CHANGE: u8 = rights::READ | rights::WRITE;

/// More would leave too few handles for the rest.
const MAX_GIVEN: usize = 96;

/// The files that a command gets because of its arguments, and what it may do with them.
/// That's the least that lets it do what it says about itself, and never more than this
/// program may do.
fn files_for(needs: &Needs, command: &Command) -> Result<Vec<(Name, u8)>, i32> {
    if let Some(unknown) = &command.unknown {
        let scripts = unknown.scripts.iter();
        let scripts = scripts.map(|name| (*name, rights::READ));
        return Ok(scripts.chain(command.opened).collect());
    }
    let mut files: Vec<(Name, u8)> = Vec::new();
    let mut add = |name: Name, rights| {
        let same = files
            .iter_mut()
            .find(|(other, _)| other.get() == name.get());
        match same {
            Some((_, old)) => *old |= rights,
            None => files.push((name, rights)),
        }
    };
    let words: Vec<_> = command.arguments.iter().map(String::as_str).collect();
    needs.files_in(&words, |word, mode| {
        // The command can say best what is wrong with a path.
        let Ok(name) = command.directory.join(word.as_bytes()) else {
            return;
        };
        let parent = name.parent();
        let kind = crate::status::status_of(&name).map(|status| status.is_directory());
        match (mode, kind) {
            (Mode::Read, Ok(true)) if is_above(&name) => {
                for inside in files::mounts_in(&name) {
                    add(inside, rights::READ);
                }
            }
            (Mode::Read, Ok(_)) => add(name, rights::READ),
            (Mode::Read, Err(_)) => {}
            (Mode::Write, _) | (Mode::Into, Ok(true)) => add(name, CHANGE),
            // This program can't change what is in there either. So that the command says that,
            // and not that nothing is there, it may see what this program sees.
            (Mode::Folder | Mode::Make, Ok(_)) if is_above(&parent) => {
                if is_above(&name) {
                    for inside in files::mounts_in(&name) {
                        add(inside, rights::READ);
                    }
                } else {
                    add(name, rights::READ);
                }
            }
            (Mode::Make, _) => {
                let mut place = parent;
                while place.get() != b"" && crate::status::status_of(&place).is_err() {
                    place = place.parent();
                }
                add(place, CHANGE);
            }
            _ => add(parent, CHANGE),
        }
    });
    // What is in a directory that it gets anyway needs no capability of its own.
    let all = files.clone();
    files.retain(|(name, rights)| {
        let covers = |(other, more): &(Name, u8)| {
            name.get() != other.get() && name.inside(other).is_some() && rights & !more == 0
        };
        is_above(name) || !all.iter().any(|other| !is_above(&other.0) && covers(other))
    });
    if files.len() > MAX_GIVEN {
        return Err(E2BIG);
    }
    Ok(files)
}

/// Whether a directory is only on the way to those that this program has.
fn is_above(name: &Name) -> bool {
    matches!(files::find(name), Ok(Some(Kind::Directory)))
}

/// Makes a grant of a directory, to write there too if this program can.
fn share_directory(name: &Name) -> Option<Endpoint> {
    share_file(name, CHANGE)
}

fn share_file(name: &Name, rights: u8) -> Option<Endpoint> {
    // Otherwise it's only on the way to others.
    share_found(files::find(name), rights)
}

/// Makes a grant of what [`files::find`] or [`files::find_own`] found.
pub(crate) fn share_found(
    found: Result<Option<Kind>, files::Failure>,
    rights: u8,
) -> Option<Endpoint> {
    let Ok(Some(Kind::Served(at, rest))) = found else {
        return None;
    };
    let share = |files: &mut rt::files::Services| {
        let status = files.status(at, rest.get())?;
        let limit = rights & WITHOUT_PRIVATE;
        let rights = status.rights & rights;
        let kind = if status.is_directory {
            flags::DIRECTORY
        } else {
            0
        };
        let open = files.open(at, rest.get(), u64::from(rights) | kind)?;
        let grant = files.share(open, rights | limit);
        files.close(open)?;
        grant
    };
    service::with(share).ok()
}

/// Makes a grant for a file that isn't there, so that whoever gets it can make it. It's only
/// good as long as `names` has it.
fn share_name(name: &Name, rights: u8, names: &mut Vec<ServedFile>) -> Option<Endpoint> {
    if rights & rights::WRITE == 0 {
        return None;
    }
    let Ok(Some(Kind::Served(at, rest))) = files::find(name) else {
        return None;
    };
    // This program may have no more than the name itself.
    if rest.get().is_empty() {
        return service::with(|files| files.share(at, rights)).ok();
    }
    let flags = u64::from(rights) | flags::NAME;
    let open = service::with(|files| files.open(at, rest.get(), flags)).ok()?;
    names.push(ServedFile(open));
    service::with(|files| files.share(open, rights)).ok()
}

/// The same for a path that a file of needs names. If it's one of the user's own, this
/// makes it.
fn share_only(only: Directory) -> Option<(String, Endpoint)> {
    let path = match only.path.strip_prefix("~/") {
        Some(rest) => {
            let path = alloc::format!("{}/{rest}", downloads::home()?.to_str().ok()?);
            make_above(&path, rest)?;
            let _ = paths::make_directory(&Name::new(path.as_bytes()).ok()?);
            path
        }
        None if only.path == "~" => {
            return share_own("", only.only_read);
        }
        None => String::from(only.path),
    };
    let rights = if only.only_read { rights::READ } else { CHANGE };
    let grant = share_file(&Name::new(path.as_bytes()).ok()?, rights)?;
    Some((path, grant))
}

/// Makes the directories on the way to `rest`, which is the end of the path.
fn make_above(path: &str, rest: &str) -> Option<()> {
    let above = path.len() - rest.len();
    for (end, _) in rest.match_indices('/') {
        // It may be there already.
        let _ = paths::make_directory(&Name::new(&path.as_bytes()[..above + end]).ok()?);
    }
    Some(())
}

/// Shares one file of the user's own by its path in there, and makes it if it's missing.
/// Nothing beside it comes along.
fn share_own_file(rest: &str) -> Option<(String, Endpoint)> {
    let path = alloc::format!("{}/{rest}", downloads::home()?.to_str().ok()?);
    make_above(&path, rest)?;
    let name = Name::new(path.as_bytes()).ok()?;
    if let Ok(Some(Kind::Served(at, inside))) = files::find(&name) {
        let _ = service::with(|files| {
            let new = flags::WRITE | flags::CREATE | flags::EXCLUSIVE;
            let open = files.open(at, inside.get(), new)?;
            files.close(open)
        });
    }
    // A directory in its place isn't what the program asked for.
    if crate::status::status_of(&name).ok()?.is_directory() {
        return None;
    }
    Some((path, share_file(&name, CHANGE)?))
}

/// Shares one of the user's own directories by its path in there, if it's there. All of it is
/// everything but what is private.
fn share_own(path: &str, only_read: bool) -> Option<(String, Endpoint)> {
    let home = downloads::home()?.to_str().ok()?;
    let change = if only_read { rights::READ } else { CHANGE };
    let (path, rights) = match path {
        "" => (String::from(home), change | WITHOUT_PRIVATE),
        path => (alloc::format!("{home}/{path}"), change),
    };
    let grant = share_file(&Name::new(path.as_bytes()).ok()?, rights)?;
    Some((path, grant))
}

/// Lets a program reach the computers that it needs. Without any in its arguments, that
/// can be none.
fn grant_network(
    needs: Network,
    arguments: &[String],
    supply: &Supply,
) -> Result<Option<u64>, i32> {
    let Ok(all) = start::capability(NETWORK) else {
        return Ok(None);
    };
    let rules = match needs {
        Network::Nothing => return Ok(None),
        Network::Internet => String::from("internet"),
        Network::All => String::from("*"),
        Network::Named | Network::NamedWithWww => {
            let hosts = arguments.iter().skip(1).filter_map(|text| host_in(text));
            let forms = hosts.flat_map(|host| {
                let other = match needs {
                    Network::NamedWithWww => www_form(host),
                    _ => None,
                };
                let all = [Some(("", host)), other].into_iter().flatten();
                all.map(|(before, rest)| [before, rest].concat())
            });
            forms.collect::<Vec<_>>().join(" ")
        }
    };
    if rules.is_empty() {
        return Ok(None);
    }
    if rules.len() > MAX_RULES {
        return Err(E2BIG);
    }
    let (space, _) = heap::source();
    match network::share(Endpoint(all), &rules, space, supply) {
        Ok(grant) => Ok(Some(grant)),
        // The service may come back, and the program can say best what it misses.
        Err(network::Failure::Unreachable) => Ok(None),
        Err(_) => Err(ENOMEM),
    }
}

// What happens after that.

/// Notices which programs ended.
pub fn look() {
    let mut any = false;
    while let Some(number) = CHILDREN.with(|children| {
        children
            .iter()
            .position(|child| child.result.is_none() && status(child.thread) != Ok(Status::Running))
    }) {
        const SEGMENTATION_FAULT: i32 = 11;
        let thread = CHILDREN.with(|children| children[number].thread);
        let result = match status(thread) {
            Ok(Status::Exited(code)) => (code as i32 & 0xff) << 8,
            // Another program ended it, see `end_lent`. Which signal that wanted to send is
            // lost, but it couldn't have been ignored.
            Err(_) => signals::SIGKILL,
            _ => SEGMENTATION_FAULT,
        };
        finish(number, result);
        any = true;
    }
    if any {
        end_together();
        signals::deliver(signals::SIGCHLD);
        threads::changed();
    }
}

/// Ends terminals without their shells, and shells without their terminals. Nobody waits for
/// such a shell, so it's forgotten, but its terminal ends with the same result.
fn end_together() {
    let left = |children: &mut Vec<Child>| {
        let runs = |process| {
            let mut all = children.iter();
            all.any(|child: &Child| child.process == process && child.result.is_none())
        };
        children.iter().find_map(|child| {
            let terminal = child.terminal?;
            match (child.result.is_none(), runs(terminal)) {
                (true, false) => Some((child.process, signals::SIGKILL)),
                (false, true) => Some((terminal, child.result?)),
                _ => None,
            }
        })
    };
    while let Some((process, result)) = CHILDREN.with(left) {
        let place = CHILDREN.with(|all| all.iter().position(|child| child.process == process));
        finish(place.expect("it was just there"), result);
    }
    CHILDREN.with(|all| all.retain(|child| child.terminal.is_none() || child.result.is_none()));
}

/// For how many microseconds CPUs worked for children that ended, and that someone waited for.
pub fn children_cpu_time() -> u64 {
    WAITED_FOR.load(Ordering::Relaxed)
}

/// Takes back everything that a program had, which ends it if it still runs.
fn finish(number: usize, result: i32) {
    let (thread, account, ends, has_terminal, names, directory) = CHILDREN.with(|children| {
        let child = &mut children[number];
        child.result = Some(result);
        let ends = core::mem::take(&mut child.ends);
        let names = core::mem::take(&mut child.names);
        (
            child.thread,
            child.account,
            ends,
            child.has_terminal,
            names,
            child.directory.take(),
        )
    });
    drop(names);
    // The kernel forgets it with the thread.
    let used = cpu_time(thread).unwrap_or(0);
    CHILDREN.with(|children| children[number].cpu_time = used);
    let _ = delete(thread);
    end_account(account);
    // Only now, because before that it could still have the directory open.
    if let Some(directory) = directory {
        downloads::tidy(&directory);
    }
    release(&ends);
    if has_terminal {
        terminal::take_back(result & 0x7f != 0);
    }
}

fn signal_all(signal: i32, is_meant: impl Fn(&Child) -> bool) -> Result<(), i32> {
    let mut found = Err(ESRCH);
    let mut any = false;
    for number in 0..CHILDREN.with(|children| children.len()) {
        let (is_meant, runs) =
            CHILDREN.with(|all| (is_meant(&all[number]), all[number].result.is_none()));
        if !is_meant {
            continue;
        }
        found = Ok(());
        if runs && signals::is_deadly(signal) {
            finish(number, signal);
            any = true;
        }
    }
    if any {
        end_together();
        signals::deliver(signals::SIGCHLD);
        threads::changed();
    }
    found
}

/// The same for programs that whoever started this one lets it end. This program ends
/// right after that, or else the other one only notices when it looks for another reason.
fn end_lent(signal: i32, is_meant: impl Fn(i32, i32) -> bool) -> Result<(), i32> {
    const EPERM: i32 = 1;
    let mut found = Err(ESRCH);
    let lent = start::page().capabilities().filter_map(|(name, handle)| {
        let (process, group) = name.strip_prefix(END)?.split_once(':')?;
        Some((process.parse().ok()?, group.parse().ok()?, handle))
    });
    for (process, group, handle) in lent.chain(proc::all()) {
        if !is_meant(process, group) {
            continue;
        }
        if handle == NO_CAPABILITY {
            // This program sees it, but that's all.
            found = found.or(Err(EPERM));
            continue;
        }
        if signal != 0 && !signals::is_deadly(signal) {
            // Nothing can stop a program or wake it up.
            return Err(EINVAL);
        }
        if signal == 0 || Ender(handle).end().is_ok() {
            found = Ok(());
        }
    }
    found
}

pub fn signal(process: i32, signal: i32) -> Result<(), i32> {
    signal_all(signal, |child| child.process == process)
        .or_else(|_| end_lent(signal, |other, _| other == process))
}

pub fn signal_group(group: i32, signal: i32) -> Result<(), i32> {
    signal_all(signal, |child| child.group == group)
        .or_else(|_| end_lent(signal, |_, other| other == group))
}

const WNOHANG: i32 = 1;

/// Waits for a program to end. Returns none if there is nothing yet.
fn wait_for(which: i32, options: i32, keeps: bool) -> Result<Option<(i32, i32, u64)>, i32> {
    let is_meant = |child: &Child| match which {
        -1 => true,
        0 => child.group == OWN_GROUP,
        1.. => child.process == which,
        _ => child.group == -which,
    };
    look();
    let find = || {
        CHILDREN.with(|children| {
            let place = children
                .iter()
                .position(|child| is_meant(child) && child.result.is_some());
            match place {
                Some(place) => {
                    let found = &children[place];
                    let found = (found.process, found.result.unwrap_or(0), found.cpu_time);
                    if !keeps {
                        WAITED_FOR.fetch_add(found.2, Ordering::Relaxed);
                        children.remove(place);
                    }
                    Some(Ok(found))
                }
                None if !children.iter().any(is_meant) => Some(Err(ECHILD)),
                None => None,
            }
        })
    };
    let end = (options & WNOHANG != 0).then_some(0);
    wait(end, find, || None).transpose()
}

/// # Safety
/// `result` must be null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn waitpid(which: i32, result: *mut i32, options: i32) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe { wait4(which, result, options, null_mut()) }
}

/// # Safety
/// `result` and `usage` must each be null or valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn wait4(which: i32, result: *mut i32, options: i32, usage: *mut Usage) -> i32 {
    let _lock = hold();
    match wait_for(which, options, false) {
        Ok(Some((process, how, used))) => {
            if !result.is_null() {
                // SAFETY: the caller guarantees it.
                unsafe { result.write(how) };
            }
            if !usage.is_null() {
                // SAFETY: as above.
                unsafe { usage.write(system::usage(used)) };
            }
            process
        }
        Ok(None) => 0,
        Err(error) => set_errno(error),
    }
}

/// # Safety
/// As for [`waitpid`].
#[unsafe(no_mangle)]
unsafe extern "C" fn wait3(result: *mut i32, options: i32, usage: *mut Usage) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe { wait4(-1, result, options, usage) }
}

/// # Safety
/// As for [`waitpid`].
#[unsafe(export_name = "wait")]
unsafe extern "C" fn wait_for_any(result: *mut i32) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe { waitpid(-1, result, 0) }
}

/// Whether there is no need to wait for this program.
pub(crate) fn has_ended(process: i32) -> bool {
    CHILDREN.with(|children| {
        let child = children.iter().find(|child| child.process == process);
        child.is_none_or(|child| child.result.is_some())
    })
}

/// A file that can be read once the program ended.
#[unsafe(no_mangle)]
extern "C" fn pidfd_open(process: i32, flags: u32) -> i32 {
    let _lock = hold();
    let is_there = |children: &mut Vec<Child>| children.iter().any(|c| c.process == process);
    if !CHILDREN.with(is_there) {
        return set_errno(ESRCH);
    }
    descriptors::add_new(What::Process(process), flags as i32)
}

/// A program that another one started has it, and a service finds it by name.
fn launcher() -> Option<Endpoint> {
    let own = start::capability(LAUNCHER).map(Endpoint);
    own.or_else(|_| look_up(LAUNCHER)).ok()
}

/// What C gets for the launcher's answer.
fn started(answer: Result<Answer, Error>) -> i32 {
    match answer {
        Ok(Answer::Started) => 0,
        Ok(Answer::Unknown) => set_errno(Failure::NotFound as i32),
        Ok(Answer::TakesNoFile) => set_errno(ENOTSUP),
        _ => set_errno(Failure::TryAgain as i32),
    }
}

/// # Safety
/// `name` and `path` must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn launch_with_file(name: *const c_char, path: *const c_char) -> i32 {
    let _lock = hold();
    let Some(launcher) = launcher() else {
        return set_errno(ENOSYS);
    };
    // SAFETY: the caller guarantees it.
    let (name, path) = unsafe { (CStr::from_ptr(name), CStr::from_ptr(path)) };
    let Ok(name) = name.to_str() else {
        return set_errno(EILSEQ);
    };
    let path = match Name::current().join(path.to_bytes()) {
        Ok(path) => path,
        Err(why) => return set_errno(why as i32),
    };
    // Only a path, for programs that have this directory themselves, such as a file manager.
    if crate::status::status_of(&path).is_ok_and(|status| status.is_directory()) {
        let path = [b"/", path.get()].concat();
        return started(launcher::show(launcher, name, &path));
    }
    // The launcher leaves out what the program doesn't need.
    let Some(grant) = share_file(&path, CHANGE) else {
        return set_errno(Failure::NotFound as i32);
    };
    let file = path.get().rsplit(|&byte| byte == b'/').next();
    let result = launcher::open_file(launcher, name, grant, file.unwrap_or_default());
    let _ = delete(grant.0);
    started(result)
}

/// # Safety
/// `name` and `path` must be C strings.
#[unsafe(no_mangle)]
unsafe extern "C" fn launch_in_directory(name: *const c_char, path: *const c_char) -> i32 {
    let _lock = hold();
    let Some(launcher) = launcher() else {
        return set_errno(ENOSYS);
    };
    // SAFETY: the caller guarantees it.
    let (name, path) = unsafe { (CStr::from_ptr(name), CStr::from_ptr(path)) };
    let Ok(name) = name.to_str() else {
        return set_errno(EILSEQ);
    };
    let path = match Name::current().join(path.to_bytes()) {
        Ok(path) => path,
        Err(why) => return set_errno(why as i32),
    };
    // The launcher doesn't say whether it's there, since not everyone who asks may know.
    match crate::status::status_of(&path) {
        Ok(status) if status.is_directory() => {}
        Ok(_) => return set_errno(Failure::NotDirectory as i32),
        Err(why) => return set_errno(why as i32),
    }
    let path = [b"/", path.get()].concat();
    started(launcher::open_in(launcher, name, &path))
}

/// # Safety
/// `name` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn launch(name: *const c_char) -> i32 {
    let _lock = hold();
    let Some(launcher) = launcher() else {
        return set_errno(ENOSYS);
    };
    // SAFETY: the caller guarantees it.
    let Ok(name) = unsafe { CStr::from_ptr(name) }.to_str() else {
        return set_errno(EILSEQ);
    };
    match launcher::open(launcher, name) {
        Ok(Answer::Started) => 0,
        Ok(Answer::Unknown) => set_errno(Failure::NotFound as i32),
        _ => set_errno(Failure::TryAgain as i32),
    }
}

/// # Safety
/// `about` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn waitid(kind: i32, which: i32, about: *mut [i32; 32], options: i32) -> i32 {
    const P_ALL: i32 = 0;
    const P_PID: i32 = 1;
    const P_PGID: i32 = 2;
    const P_PIDFD: i32 = 3;
    const WNOWAIT: i32 = 0x100_0000;
    const CLD_EXITED: i32 = 1;
    const CLD_KILLED: i32 = 2;
    let _lock = hold();
    let which = match kind {
        P_ALL => -1,
        P_PID => which,
        P_PGID => -which,
        P_PIDFD => match descriptors::get(which) {
            Ok(open) => match open.what {
                What::Process(process) => process,
                _ => return set_errno(EINVAL),
            },
            Err(_) => return set_errno(EBADF),
        },
        _ => return set_errno(EINVAL),
    };
    let mut all = [0; 32];
    match wait_for(which, options, options & WNOWAIT != 0) {
        Ok(Some((process, how, _))) => {
            all[0] = signals::SIGCHLD;
            all[2] = if how & 0x7f == 0 {
                CLD_EXITED
            } else {
                CLD_KILLED
            };
            all[4] = process;
            all[6] = if how & 0x7f == 0 { how >> 8 } else { how };
        }
        Ok(None) => {}
        Err(error) => return set_errno(error),
    }
    // SAFETY: the caller guarantees it.
    unsafe { about.write(all) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn getpgrp() -> i32 {
    proc::own_numbers().map_or(OWN_GROUP, |(_, group)| group)
}

#[unsafe(no_mangle)]
extern "C" fn getpgid(process: i32) -> i32 {
    if matches!(process, 0 | OWN_GROUP) {
        return OWN_GROUP;
    }
    let find = |children: &mut Vec<Child>| {
        let child = children.iter().find(|child| child.process == process)?;
        Some(child.group)
    };
    CHILDREN.with(find).unwrap_or_else(|| set_errno(ESRCH))
}

#[unsafe(no_mangle)]
extern "C" fn setpgid(process: i32, group: i32) -> i32 {
    const EPERM: i32 = 1;
    if matches!(process, 0 | OWN_GROUP) {
        return match group {
            0 | OWN_GROUP => 0,
            _ => set_errno(EPERM),
        };
    }
    let check = |children: &mut Vec<Child>| {
        let child = children.iter().find(|child| child.process == process)?;
        let group = if group == 0 { process } else { group };
        // It started already, with a terminal that knows its group.
        Some(match child.group == group {
            true => 0,
            false => set_errno(EACCES),
        })
    };
    CHILDREN.with(check).unwrap_or_else(|| set_errno(ESRCH))
}

// `spawn.h`.

/// # Safety
/// `list` must have pointers to C strings, up to a null pointer, and all must stay.
unsafe fn texts<'a>(list: *const *const c_char) -> Result<Vec<&'a str>, i32> {
    let mut all = Vec::new();
    if list.is_null() {
        return Ok(all);
    }
    loop {
        // SAFETY: the caller guarantees it.
        let text = unsafe {
            let text = *list.add(all.len());
            if text.is_null() {
                return Ok(all);
            }
            CStr::from_ptr(text)
        };
        all.push(text.to_str().map_err(|_| EILSEQ)?);
    }
}

/// Returns an error instead of setting `errno`.
///
/// # Safety
/// As in C.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn posix_spawn(
    process: *mut i32,
    path: *const c_char,
    actions: *const Actions,
    attributes: *const Attributes,
    arguments: *const *const c_char,
    environment: *const *const c_char,
) -> i32 {
    const SETPGROUP: i32 = 2;
    let _lock = hold();
    // SAFETY: the caller guarantees all of it.
    let result = unsafe {
        let actions = actions.as_ref().and_then(|actions| actions.list.as_ref());
        (|| {
            let attributes = attributes.as_ref();
            let attributes = attributes.filter(|this| this.flags & SETPGROUP != 0);
            let (files, directory) = files_after(actions.map_or(&[], Vec::as_slice))?;
            // Its input says which terminal it's in, if this program made some.
            let own = files.iter().find_map(|(number, open)| match open.what {
                What::Shell(own) if *number == 0 => Some(own),
                _ => None,
            });
            let console = own.map(pty::console).transpose().map_err(number_of)?;
            let result = spawn(Command {
                name: Name::new(CStr::from_ptr(path).to_bytes()).map_err(|why| why as i32)?,
                arguments: texts(arguments)?.into_iter().map(String::from).collect(),
                environment: texts(environment)?,
                files,
                directory,
                group: attributes.map(|attributes| attributes.group),
                unknown: None,
                terminal: console.map(|console| (console, None)),
                opened: None,
            });
            if let Some(console) = console {
                let _ = delete(console);
            }
            if let (Some(own), Ok(process)) = (own, &result) {
                pty::use_shell(own, *process);
            }
            result
        })()
    };
    match result {
        Ok(new) => {
            if !process.is_null() {
                // SAFETY: as above.
                unsafe { process.write(new) };
            }
            0
        }
        Err(error) => error,
    }
}

/// Where a program is, from the directories in `PATH`.
fn find_in_path(name: &CStr) -> Option<Vec<u8>> {
    if name.to_bytes().contains(&b'/') {
        return None;
    }
    // SAFETY: both are C strings.
    let path = unsafe {
        let path = getenv(c"PATH".as_ptr());
        if path.is_null() {
            c"/usr/bin"
        } else {
            CStr::from_ptr(path)
        }
    };
    let paths = path.to_bytes().split(|byte| *byte == b':');
    paths
        .map(|path| [path, b"/", name.to_bytes(), b"\0"].concat())
        .find(|path| {
            let name = Name::new(&path[..path.len() - 1]);
            name.is_ok_and(|name| crate::status::status_of(&name).is_ok())
        })
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawnp(
    process: *mut i32,
    name: *const c_char,
    actions: *const Actions,
    attributes: *const Attributes,
    arguments: *const *const c_char,
    environment: *const *const c_char,
) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let found = find_in_path(unsafe { CStr::from_ptr(name) });
    let path = found.as_ref().map_or(name, |path| path.as_ptr().cast());
    // SAFETY: as above.
    unsafe { posix_spawn(process, path, actions, attributes, arguments, environment) }
}

/// The child of `vfork` becomes the new program. That can't take the place of any other, so this one waits for it, and ends
/// with it.
///
/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn execve(
    path: *const c_char,
    arguments: *const *const c_char,
    environment: *const *const c_char,
) -> i32 {
    // SAFETY: passed on to the caller.
    if let Some(error) = unsafe { crate::vfork::become_program(path, arguments, environment) } {
        return error;
    }
    let _lock = hold();
    let mut process = 0;
    let attributes = Attributes {
        flags: 2,
        group: 0,
        default: [0; 16],
        mask: [0; 16],
        rest: [0; 9],
    };
    // SAFETY: the caller guarantees it.
    let error = unsafe {
        posix_spawn(
            &raw mut process,
            path,
            core::ptr::null(),
            &raw const attributes,
            arguments,
            environment,
        )
    };
    if error != 0 {
        return set_errno(error);
    }
    terminal::hand_to(process);
    let how = match wait_for(process, 0, false) {
        Ok(Some((_, how, _))) => how,
        _ => 0,
    };
    let code = if how & 0x7f == 0 { how >> 8 } else { 128 + how };
    threads::end_program(code as u64)
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn execvp(name: *const c_char, arguments: *const *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    let found = find_in_path(unsafe { CStr::from_ptr(name) });
    let path = found.as_ref().map_or(name, |path| path.as_ptr().cast());
    // SAFETY: as above.
    unsafe { execve(path, arguments, crate::posix::environment()) }
}

/// # Safety
/// As in C.
#[unsafe(no_mangle)]
unsafe extern "C" fn execv(path: *const c_char, arguments: *const *const c_char) -> i32 {
    let _lock = hold();
    // SAFETY: the caller guarantees it.
    unsafe { execve(path, arguments, crate::posix::environment()) }
}

/// # Safety
/// `actions` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawn_file_actions_init(actions: *mut Actions) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe {
        actions.write(Actions {
            unused: [0; 2],
            list: null_mut(),
            rest: [0; 16],
        });
    }
    0
}

/// # Safety
/// `actions` must come from [`posix_spawn_file_actions_init`].
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawn_file_actions_destroy(actions: *mut Actions) -> i32 {
    // SAFETY: the caller guarantees it, and `add_action` made the list.
    unsafe {
        let list = core::mem::replace(&mut (*actions).list, null_mut());
        if !list.is_null() {
            drop(Box::from_raw(list));
        }
    }
    0
}

/// # Safety
/// As for [`posix_spawn_file_actions_destroy`].
unsafe fn add_action(actions: *mut Actions, numbers: &[i32], action: Action) -> i32 {
    if numbers
        .iter()
        .any(|n| !(0..MAX_DESCRIPTORS as i32).contains(n))
    {
        return EBADF;
    }
    // SAFETY: the caller guarantees it.
    unsafe {
        let list = &mut (*actions).list;
        if list.is_null() {
            *list = Box::into_raw(Box::default());
        }
        (**list).push(action);
    }
    0
}

/// # Safety
/// As for [`posix_spawn_file_actions_destroy`].
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawn_file_actions_adddup2(
    actions: *mut Actions,
    from: i32,
    to: i32,
) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe { add_action(actions, &[from, to], Action::Copy(from, to)) }
}

/// # Safety
/// As for [`posix_spawn_file_actions_destroy`].
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawn_file_actions_addclose(actions: *mut Actions, number: i32) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe { add_action(actions, &[number], Action::Close(number)) }
}

/// # Safety
/// As for [`posix_spawn_file_actions_destroy`], and `path` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawn_file_actions_addopen(
    actions: *mut Actions,
    number: i32,
    path: *const c_char,
    flags: i32,
    _mode: u32,
) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe {
        let path = CStr::from_ptr(path).to_bytes().to_vec();
        add_action(actions, &[number], Action::Open(number, path, flags))
    }
}

/// # Safety
/// As for [`posix_spawn_file_actions_destroy`], and `path` must be a C string.
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawn_file_actions_addchdir_np(
    actions: *mut Actions,
    path: *const c_char,
) -> i32 {
    // SAFETY: passed on to the caller.
    unsafe {
        let path = CStr::from_ptr(path).to_bytes().to_vec();
        add_action(actions, &[], Action::Directory(path))
    }
}

/// # Safety
/// `attributes` must be valid for a write.
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawnattr_init(attributes: *mut Attributes) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { attributes.write_bytes(0, 1) };
    0
}

#[unsafe(no_mangle)]
extern "C" fn posix_spawnattr_destroy(_attributes: *mut Attributes) -> i32 {
    0
}

/// Only the one about groups does anything. New programs always start with all signals
/// as usual.
///
/// # Safety
/// `attributes` must come from [`posix_spawnattr_init`].
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawnattr_setflags(attributes: *mut Attributes, flags: i16) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*attributes).flags = flags.into() };
    0
}

/// # Safety
/// As for [`posix_spawnattr_setflags`].
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawnattr_setpgroup(attributes: *mut Attributes, group: i32) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*attributes).group = group };
    0
}

/// # Safety
/// As for [`posix_spawnattr_setflags`], and `set` must be valid.
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawnattr_setsigdefault(
    attributes: *mut Attributes,
    set: *const [u64; 16],
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*attributes).default = *set };
    0
}

/// # Safety
/// As for [`posix_spawnattr_setsigdefault`].
#[unsafe(no_mangle)]
unsafe extern "C" fn posix_spawnattr_setsigmask(
    attributes: *mut Attributes,
    set: *const [u64; 16],
) -> i32 {
    // SAFETY: the caller guarantees it.
    unsafe { (*attributes).mask = *set };
    0
}
