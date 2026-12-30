//! The first program. It starts every other one from the service list, gives each
//! only what the list says, and restarts services that crash.

#![no_std]
#![no_main]

mod pci;
mod power;
mod services;
mod usr;
mod zone;

use abi::{Error, FRAME_SIZE, access, init, kind, rights};
use core::{
    fmt::{self, Write},
    num::NonZeroU32,
};
use pci::Found;
use rt::{
    Endpoint, Event, Log, Message, Notification,
    accounts::{self, User},
    clock, files,
    loader::{Child, LoadError, WINDOW, add_tables, map_whole_file},
    names, network,
    object::{
        self, Status, copy, delete, make, make_region, narrow, reset, set_urgency, status, watch,
    },
    pool::{self, Account, Opened},
    reply,
    service::{DRIVER, PING},
    services::{
        self as list, Answer, CAN_POWER_OFF, List, POWER_OFF, REBOOT, RESTART, START, STOP, State,
    },
    shell,
    start::{Builder, Full},
};
use service_list::{
    ACCOUNTS, BUS, COMPOSITOR, Extra, FILES, HATPAKS, Keep, MAX_EXTRAS, MAX_OPENERS, MAX_SERVICES,
    MEMORY, NETWORK, PERMISSIONS, PICKER, SOUND, Service, Set, Storage, TPM, UPDATES, When,
    are_partners, can_start_again, check, client_badge, in_home, needing,
};
use usr::Problem;
use virtio::LOCATION;

rt::entry!(main);

const LOG: Log = Log(init::LOG);

const _: () = assert!(MAX_SERVICES == list::MAX && service_list::MAX_NAME == list::NAME);
const _: () = assert!(service_list::MAX_USES == rt::names::MAX);
/// How often a service may crash before init leaves it stopped.
const MAX_RESTARTS: u32 = 3;
/// If it ran for this long, in milliseconds, those before don't count any more.
const FORGIVEN_AFTER: u64 = 60_000;
/// How long the login screen waits between two starts after that, in milliseconds. Init never
/// gives up on it, because without it nobody could use the computer any more.
const LOGIN_RETRY_AFTER: u64 = 5000;

/// How often init checks that every service still answers, in milliseconds.
const CHECK_EVERY: u32 = 1000;
/// How long a service may take to answer. One that works on a single request
/// for longer than this looks like it hangs.
const ANSWER_WITHIN: NonZeroU32 = NonZeroU32::new(3000).unwrap();
/// How often in a row one that may wait for a disk or a GPU can miss that. If the computer
/// that runs the virtual machine is busy, they can take many seconds.
const MAX_MISSED: u32 = 20;
/// How long a service may take from its start until it's ready.
const READY_WITHIN: u64 = 10_000;

/// Bits of init's notification. Service `i` may have ended if bit `i % ENDED` is set, which
/// it shares with others, and is ready if bit `READY + i` is. Someone wants a program from
/// opener `i` started if bit `ASKS + i` is, see [`Init::openers`].
const ENDED: usize = 20;
const READY: usize = ENDED;
const ASKS: usize = READY + MAX_SERVICES;
const _: () = assert!(ASKS + MAX_OPENERS <= 64);

/// Badges of the capabilities that let a program ask init for something. Each allows one
/// kind of thing.
const MAY_RESTART: u64 = 1;
const MAY_TURN_OFF: u64 = 2;
const MAY_LOG_IN: u64 = 3;
const MAY_STOP: u64 = 4;

/// How long the files may take to get to the disk before the computer turns off.
const SAVED_WITHIN: NonZeroU32 = NonZeroU32::new(30_000).unwrap();

/// What a program asked init for.
enum Asked {
    Restart(usize),
    /// With all that need it.
    Stop(usize, Set),
    Start(usize),
    PowerOff,
    Reboot,
    LogIn(User),
    LogOut,
}

macro_rules! log {
    ($($arg:tt)*) => {
        // Without its log, init can still do its job.
        let _ = LOG.line(format_args!($($arg)*));
    };
}

/// What happens to a service that ended.
enum Next {
    Restart,
    Stop,
    GiveUp,
    /// It starts again once someone logs in or out.
    Wait,
}

/// What init keeps about each service. All but the thread outlives a restart.
#[derive(Clone, Copy)]
struct Running {
    state: State,
    /// The memory for one copy of the program.
    region: u64,
    /// A small region with just the endpoint, so that init can destroy it.
    endpoint_region: u64,
    endpoint: u64,
    thread: u64,
    /// When the thread started.
    started: u64,
    restarts: u32,
    /// How often in a row it didn't answer in time.
    missed: u32,
    /// The number of its account in the pool.
    account: Option<u64>,
    /// Someone stopped it, so nothing but them starts it again.
    held: bool,
    /// Its endpoint is gone, so it can't start any more.
    given_up: bool,
}

struct Init {
    services: &'static [Service<'static>],
    /// The program file of each. Those without one come from `/usr`.
    programs: [Option<&'static [u8]>; MAX_SERVICES],
    /// Gets those.
    usr: usr::Loader,
    /// If the file service didn't answer in time, init looks after the others until then.
    usr_busy_until: u64,
    /// Whether nobody wanted anything when init last looked.
    is_idle: bool,
    running: [Option<Running>; MAX_SERVICES],
    events: u64,
    /// Where programs ask for something.
    calls: u64,
    /// How the computer turns off, if it says so.
    power: Option<acpi::Power>,
    /// The files loaded with the kernel.
    files: Files,
    /// Which page has the registers of the TPM, if there is one.
    tpm: Option<u64>,
    /// The device of each service that drives one.
    devices: [Option<Found>; MAX_SERVICES],
    /// What everyone who may see it can read about the services.
    list: &'static List,
    /// The frame with that.
    list_frame: u64,
    /// All memory for the pool. It stays the same when the service for that restarts.
    pool: [Option<u64>; MAX_POOL_REGIONS],
    /// Whether the last login ended because the user's encrypted home couldn't be used. The
    /// login screen says so.
    lost_home: bool,
    /// Who is logged in. Without a service for accounts, that never changes.
    user: Option<User>,
    /// Where [`zone::find`] puts what it finds.
    zone: zone::Buffer,
    zone_length: usize,
    /// Whether the computer turns off or restarts, so that no service starts again.
    turning_off: bool,
}

/// The kernel's memory is mostly in one or two regions.
const MAX_POOL_REGIONS: usize = 8;
/// Smaller ones aren't worth a handle. In frames.
const SMALLEST_POOL_REGION: u64 = 1024;

/// Takes what is left of one of the kernel's regions, but for less than a hundredth.
fn take_rest(region: u64) -> Option<u64> {
    // Nothing says how much is left, but asking for too much is harmless.
    let mut frames = u64::from(u32::MAX >> 4);
    while frames >= SMALLEST_POOL_REGION {
        if let Ok(rest) = make_region(region, frames) {
            return Some(rest);
        }
        frames -= (frames / 128).max(1);
    }
    None
}

/// The kernel accepts no more.
const MAX_FILES: usize = 48;

/// Where init reads some of the files, and how much room there is for each.
/// Nothing else uses addresses like that.
const FILES_START: u64 = 0x40_0000_0000;
const FILE_ROOM: u64 = 1 << 28;

const fn place(i: usize) -> u64 {
    FILES_START + i as u64 * FILE_ROOM
}

/// The lower half of the argument picks the service list. Init ends
/// when all programs that run once have, except with lists 0, 5, 9, 19, 21, 40 and 43, which are for
/// people to watch. List 0 comes from a file of the image.
fn main(argument: usize) -> u64 {
    let argument = argument as u64;
    let (files, regions, list) = (argument >> 48, argument >> 32 & 0xffff, argument as u32);
    let chosen = match list {
        // Chosen below.
        0 => &[],
        40 => services::DESKTOP,
        9 => services::CONSOLE,
        21 => services::HEADLESS,
        11 => services::FRAGILE,
        12 => services::DESKTOP_ONCE,
        14 => services::TWO_SHELLS,
        1 => services::NORMAL,
        2 => services::CRASHES,
        4 | 5 => services::BLOOD,
        6 => services::HANGS,
        7 => services::TYPING,
        8 => services::CONSOLE_ONCE,
        13 => services::WITH_FILES,
        15 => services::C_FILES,
        16 => services::WITH_DISK,
        17 => services::WITH_FRAGILE_DISK,
        18 => services::WESTON_ONCE,
        19 => services::WESTON_DESKTOP,
        43 => services::LABWC_DESKTOP,
        27 => services::LABWC_ONCE,
        28 => services::LABWC_RIGHTS,
        29 => services::WESTON_RIGHTS,
        20 => services::WITH_DAMAGE,
        30 => services::WITH_NETWORK,
        31 => services::WITH_FRAGILE_NETWORK,
        32 => services::WITH_REAL_NETWORK,
        34 => services::C_NETWORK,
        35 => services::C_PROGRAMS,
        36 => services::C_PROGRAMS_WITH_THREADS,
        37 => services::ONLINE_WESTON_ONCE,
        39 => services::C_FONTS,
        50 => services::WESTON_CRAMPED,
        38 => services::FISH_ONCE,
        53 => services::FISH_WITH_GPU,
        51 => services::MEMORY_CRASHES,
        23 => services::WITH_VERSIONS,
        24 => services::WITH_SOUND,
        25 => services::WITHOUT_SOUND,
        52 => services::WITH_FRAGILE_SOUND,
        54 => services::WITH_SOUND_AND_NO_TIME,
        44 => services::WITH_BUSY_DISK,
        73 => services::WITH_SPEED,
        70 => services::WITH_ENCRYPTED_HOME,
        71 => services::WITH_BUSY_HOME,
        72 => services::WITH_CRAMPED_HOME,
        74 => services::WITH_MOVING_HOME,
        41 => services::WITH_POOL,
        42 => services::C_MEMORY,
        60 => services::C_LAZY,
        61 => services::C_GUARD,
        62 => services::C_OWN_GUARD,
        63 => services::C_CODE_GUARD,
        65 => services::C_TRAP,
        _ => services::CIRCLE,
    };
    if list == 45 {
        return check_copy();
    }
    let watched = matches!(list, 0 | 5 | 9 | 19 | 21 | 40 | 43);
    let result = match list {
        0 => run_own_list(regions, files),
        _ => start(chosen, regions, files, !watched),
    };
    match result {
        Ok(()) => 0,
        Err(error) => {
            log!("init: {error:?}");
            1
        }
    }
}

/// Starts one of the lists that are part of init.
fn start(services: &'static [Service], regions: u64, files: u64, end: bool) -> Result<(), Error> {
    let files = Files::new(regions, files)?;
    Init::new(services, regions, files)?.run(end)
}

/// Starts the list of this image. If that can't work, people still get a shell to look
/// around.
fn run_own_list(regions: u64, files: u64) -> Result<(), Error> {
    let files = Files::new(regions, files)?;
    if let Some(services) = read_list(&files, files.memory)? {
        match Init::new(services, regions, files) {
            Ok(mut init) => return init.run(false),
            Err(error) => {
                log!("init: this service list can't start: {error:?}");
            }
        }
    }
    log!("init: starting only fish");
    Init::new(services::RESCUE, regions, files)?.run(false)
}

/// Where an image has its own service list, among the files that were loaded with the
/// kernel.
const LIST_FILE: &str = "services";

/// The image's own list. Nothing if there is none, or if it has a mistake, which goes to
/// the log.
fn read_list(files: &Files, memory: u64) -> Result<Option<&'static [Service<'static>]>, Error> {
    let Some(i) = files.position(LIST_FILE) else {
        return Ok(Some(services::WESTON_DESKTOP));
    };
    let file = files.first + i as u64;
    // SAFETY: nothing else is there.
    let bytes = unsafe { map_whole_file(file, init::SPACE, memory, place(i)) }?;
    let Ok(text) = str::from_utf8(bytes) else {
        log!("init: the service list isn't text");
        return Ok(None);
    };
    static mut STORAGE: Storage = Storage::new();
    let storage = &raw mut STORAGE;
    // SAFETY: init has one thread, and only calls this once.
    let storage = unsafe { &mut *storage };
    match service_list::parse(text, storage) {
        Ok(services) => {
            log!("init: using the service list of this image");
            Ok(Some(services))
        }
        Err(problem) => {
            log!("init: the service list has a mistake in {problem}");
            Ok(None)
        }
    }
}

/// The service with the files that all others use, if there is one.
fn files_service(services: &[Service]) -> Option<usize> {
    let mut uses = services.iter().flat_map(|service| service.uses);
    let files = uses.find(|used| used.role == FILES)?;
    services.iter().position(|s| s.name == files.provider)
}

/// Room for the page tables of all [`Files`] that init reads itself, which are small.
const FILE_TABLES: u64 = 3 * MAX_FILES as u64;

/// Takes memory from the first of the kernel's regions that has enough in one piece.
fn make_first_region(regions: u64, frames: u64) -> Result<u64, Error> {
    let mut regions = init::FIRST_REGION..init::FIRST_REGION + regions;
    let made = regions.find_map(|region| make_region(region, frames).ok());
    made.ok_or(Error::OutOfMemory)
}

/// Whether the copy of the desktop's list that distros start from is still the same as the
/// real one.
fn check_copy() -> u64 {
    static mut STORAGE: Storage = Storage::new();
    let storage = &raw mut STORAGE;
    // SAFETY: init has one thread, and only calls this once.
    let storage = unsafe { &mut *storage };
    let copy = match service_list::parse(include_str!("../weston.services"), storage) {
        Ok(copy) => copy,
        Err(problem) => {
            log!("init: weston.services has a mistake in {problem}");
            return 1;
        }
    };
    let real = services::WESTON_DESKTOP;
    let same = |copy: &Service, real: &Service| {
        // A file always names the program, and never has it.
        let inside = copy.loaded.and_then(services::inside);
        *copy
            == Service {
                file: &[],
                loaded: copy
                    .loaded
                    .filter(|_| inside == Some(real.file))
                    .or(real.loaded),
                ..*real
            }
    };
    let pairs = copy.iter().zip(real);
    if let Some((_, real)) = pairs.clone().find(|(copy, real)| !same(copy, real)) {
        log!("init: weston.services has another {}", real.name);
        return 1;
    }
    if copy.len() != real.len() {
        log!("init: weston.services has another number of services");
        return 1;
    }
    0
}

impl Init {
    fn new(services: &'static [Service], regions: u64, files: Files) -> Result<Self, Error> {
        if let Err((i, problem)) = check(services) {
            let name = services.get(i).map_or("the list", |service| service.name);
            log!("init: not starting anything: {name}: {problem}");
            return Err(Error::BadArgument);
        }
        // Before anything else, so that another list can still have all the memory.
        // Those that come after the files can still be in `/usr`.
        let file_service = files_service(services);
        for (i, service) in services.iter().enumerate() {
            let waits = file_service.is_some_and(|f| needing(services, i) & 1 << f == 0);
            if !waits && !service.has_program(|name| files.position(name).is_some()) {
                let name = service.loaded.unwrap_or_default();
                log!("init: this image was built without {name}");
                return Err(Error::BadArgument);
            }
        }
        // Reading a program takes a page table for every 2 MB, each time with a spare one that
        // nothing gets back, and there are some above those. The rest is for init's own objects,
        // of which a long list needs more.
        let mut total = 96 + usr::Loader::FRAMES;
        for (i, service) in services.iter().enumerate() {
            total += service.frames + abi::TABLE_FRAMES + 2;
            let is_new = !services[..i].iter().any(|s| s.loaded == service.loaded);
            if let Some(file) = service.loaded.and_then(|name| files.find(name))
                && is_new
            {
                total += 2 * object::file(file)?.0.div_ceil(2 << 20) + 1;
            }
        }
        let Ok(memory) = make_first_region(regions, total) else {
            let size = (total * FRAME_SIZE).div_ceil(1 << 20);
            log!("init: the services need {size} MiB in one piece, and there isn't that much");
            return Err(Error::OutOfMemory);
        };
        add_tables(memory, init::SPACE, WINDOW)?;
        let mut running = [None; MAX_SERVICES];
        for (service, running) in services.iter().zip(&mut running) {
            let endpoint_region = make_region(memory, 2)?;
            *running = Some(Running {
                state: match service.keep {
                    Keep::WhenAsked => State::Stopped,
                    _ => State::Waiting,
                },
                region: make_region(memory, service.frames + abi::TABLE_FRAMES)?,
                endpoint_region,
                endpoint: make(endpoint_region, kind::ENDPOINT)?,
                thread: 0,
                started: 0,
                restarts: 0,
                missed: 0,
                account: None,
                held: false,
                given_up: false,
            });
        }
        let list_frame = make(memory, kind::FRAME)?;
        // SAFETY: it's a new frame, and nothing else here uses that page.
        let list = unsafe {
            object::map(init::SPACE, list_frame, list::ADDRESS, access::READ_WRITE)?;
            List::create(list::ADDRESS, services.iter().map(|s| s.name))
        };
        let mut devices = [None; MAX_SERVICES];
        for (service, device) in services.iter().zip(&mut devices) {
            let kinds = service.extras.iter().filter_map(|extra| match extra {
                Extra::Virtio(kind, skip) => Some((*kind, *skip)),
                _ => None,
            });
            for (kind, skip) in kinds {
                *device = pci::find(kind, skip)?;
            }
        }
        // Devices can share an interrupt line. Then a driver would hear of the other
        // device's interrupts, and couldn't stop them. So only the first one gets the line,
        // and the drivers of the others look by themselves.
        let mut taken = [None; MAX_SERVICES];
        for (i, service) in services.iter().enumerate() {
            let Some(device) = &mut devices[i] else {
                continue;
            };
            if taken.contains(&device.line) || !service.extras.contains(&Extra::VirtioInterrupt) {
                device.line = None;
            }
            taken[i] = device.line;
        }
        let mut programs = [None; MAX_SERVICES];
        for (i, service) in services.iter().enumerate() {
            programs[i] = match service.loaded {
                None => Some(service.file),
                Some(name) => {
                    // Several can run the same one, and it only has to be there once.
                    let mut before = services[..i].iter().zip(programs);
                    if let Some((_, program)) = before.find(|(s, _)| s.loaded == Some(name)) {
                        programs[i] = program;
                        continue;
                    }
                    match services::inside(name) {
                        Some(file) => Some(file),
                        None => {
                            let Some(file) = files.find(name) else {
                                continue;
                            };
                            // SAFETY: nothing else is there.
                            let file = unsafe {
                                map_whole_file(file, init::SPACE, memory, place(MAX_FILES + i))
                            };
                            Some(file?)
                        }
                    }
                }
            };
        }
        let mut pool = [None; MAX_POOL_REGIONS];
        if services
            .iter()
            .any(|s| s.extras.contains(&Extra::AllMemory))
        {
            let regions = init::FIRST_REGION..init::FIRST_REGION + regions;
            for (place, rest) in pool.iter_mut().zip(regions.filter_map(take_rest)) {
                *place = Some(rest);
            }
        }
        let mut zone = [0; _];
        let zone_length = zone::find(&mut zone).map_or(0, str::len);
        Ok(Self {
            services,
            programs,
            usr: usr::Loader::new(memory)?,
            usr_busy_until: 0,
            is_idle: false,
            running,
            pool,
            events: make(memory, kind::NOTIFICATION)?,
            calls: make(memory, kind::ENDPOINT)?,
            // Before any program gets loaded.
            power: power::find(),
            tpm: power::find_tpm(),
            files,
            devices,
            list,
            list_frame,
            lost_home: false,
            user: match services.iter().any(|s| s.extras.contains(&Extra::Sessions)) {
                true => None,
                false => Some(User::first()),
            },
            zone,
            zone_length,
            turning_off: false,
        })
    }

    fn running(&mut self, i: usize) -> &mut Running {
        self.running[i].as_mut().expect("every service has one")
    }

    fn state(&self, name: &str) -> State {
        let i = self.services.iter().position(|s| s.name == name);
        self.running[i.expect("checked before")]
            .expect("every service has one")
            .state
    }

    fn run(&mut self, end: bool) -> Result<(), Error> {
        let mut next_check = clock() + u64::from(CHECK_EVERY);
        loop {
            let more = self.start_what_can()?;
            if more {
                // Reading a program can take a while, and those that are ready meanwhile have only
                // said so. Nobody hangs just because init was busy.
                next_check = clock() + u64::from(CHECK_EVERY);
            }
            for (i, running) in self.running.iter().flatten().enumerate() {
                let state = match running.state {
                    State::Waiting if !self.may_run(i) => State::Stopped,
                    state => state,
                };
                self.list.update(i, state, running.restarts);
            }
            let busy = |r: &Running| r.state != State::Stopped;
            let mut once = self.services.iter().zip(&self.running);
            let done = once.all(|(s, r)| s.keep != Keep::Once || !r.as_ref().is_some_and(busy));
            // Also wait for services that crash whenever they start.
            let settled = self.running.iter().flatten();
            let settled = !settled.clone().any(|r| r.state == State::Starting);
            if end && done && settled {
                log!("init: all done");
                return Ok(());
            }
            let now = clock();
            if now >= next_check {
                if let Some(power) = &self.power
                    && power::was_pressed(power)?
                {
                    log!("init: someone pressed the power button");
                    self.turn_off(false)?;
                }
                self.check_services()?;
                next_check = clock() + u64::from(CHECK_EVERY);
                continue;
            }
            let left = match more {
                true => NonZeroU32::MIN,
                false => NonZeroU32::new((next_check - now) as u32).expect("it's later than now"),
            };
            let events = Notification(self.events);
            let next = Endpoint(self.calls).recv_or_wait(false, events, Some(left));
            self.is_idle = next == Err(Error::TimedOut);
            let events = match next {
                Err(Error::TimedOut) => continue,
                Ok(Event::Bits(events)) => events,
                Ok(Event::Call(request)) => {
                    let (answer, asked) = self.decide(request.badge, request.message);
                    // First, because the caller could end with what it asked for. It may be
                    // gone already.
                    let _ = reply(answer);
                    match asked {
                        Some(Asked::Restart(i)) => {
                            self.end(i, Next::Restart, format_args!("someone asked for it"))?;
                        }
                        Some(Asked::Stop(i, needing)) => self.stop(i, needing)?,
                        Some(Asked::Start(i)) => self.start_again(i),
                        Some(Asked::PowerOff) => self.turn_off(false)?,
                        Some(Asked::Reboot) => self.turn_off(true)?,
                        Some(Asked::LogIn(user)) => self.log_in(user)?,
                        Some(Asked::LogOut) => self.log_out()?,
                        None => {}
                    }
                    continue;
                }
                Err(error) => return Err(error),
            };
            for i in 0..self.services.len() {
                if events & 1 << (READY + i) != 0 {
                    self.is_ready(i)?;
                }
                if events & 1 << (i % ENDED) != 0 {
                    self.has_ended(i)?;
                }
            }
            for opener in 0..MAX_OPENERS {
                if events & 1 << (ASKS + opener) != 0 {
                    self.open(opener);
                }
            }
        }
    }

    /// What to do about a call. The badge says what the caller may ask for.
    fn decide(&mut self, badge: u64, message: Message) -> (Message, Option<Asked>) {
        let (answer, asked) = match (badge, message.label) {
            (MAY_LOG_IN, accounts::WHO) => return (accounts::who_is_there(self.user), None),
            (MAY_LOG_IN, accounts::BEGIN) => match (accounts::user_in(message), self.user) {
                (Some(user), None) => (Answer::Done, Some(Asked::LogIn(user))),
                // It asks again if it didn't get an answer in time.
                (Some(user), Some(here)) if user == here => (Answer::Done, None),
                (Some(_), Some(_)) => (Answer::InUse, None),
                (None, _) => (Answer::Unknown, None),
            },
            (MAY_LOG_IN, accounts::END) => (Answer::Done, Some(Asked::LogOut)),
            (MAY_STOP, STOP | START) => {
                let (answer, others, asked) = match self.find(message) {
                    None => (Answer::Unknown, 0, None),
                    Some(i) if message.label == STOP => self.decide_stop(i),
                    Some(i) => self.decide_start(i),
                };
                let label = answer as u64;
                let words = [others, 0, 0, 0];
                return (Message { label, words }, asked);
            }
            _ => self.decide_more(badge, message),
        };
        let answer = Message {
            label: answer as u64,
            ..Message::default()
        };
        (answer, asked)
    }

    /// The same for what has nothing to do with users.
    fn decide_more(&mut self, badge: u64, message: Message) -> (Answer, Option<Asked>) {
        match (badge, message.label) {
            (MAY_RESTART, RESTART) => {
                let Some(i) = self.find(message) else {
                    return (Answer::Unknown, None);
                };
                if let Some(refusal) = self.must_run(i) {
                    return (refusal, None);
                }
                match self.running(i).state {
                    State::Starting | State::Ready => (Answer::Done, Some(Asked::Restart(i))),
                    State::Waiting | State::Stopped => (Answer::NotRunning, None),
                }
            }
            (MAY_TURN_OFF, POWER_OFF) => match self.power {
                Some(_) => (Answer::Done, Some(Asked::PowerOff)),
                None => (Answer::Impossible, None),
            },
            (MAY_TURN_OFF, CAN_POWER_OFF) => match self.power {
                Some(_) => (Answer::Done, None),
                None => (Answer::Impossible, None),
            },
            (MAY_TURN_OFF, REBOOT) => (Answer::Done, Some(Asked::Reboot)),
            _ => (Answer::NotAllowed, None),
        }
    }

    /// The service whose name is in a call.
    fn find(&self, message: Message) -> Option<usize> {
        let words = message.words.map(u64::to_le_bytes);
        let mut services = self.services.iter();
        services.position(|s| list::short(s.name)[..] == words.as_flattened()[..list::NAME])
    }

    /// What to answer if nobody may end this service.
    fn must_run(&self, i: usize) -> Option<Answer> {
        if self.keeps_files(i) {
            Some(Answer::Needed)
        } else if self.has_all_memory(i) {
            Some(Answer::InUse)
        } else {
            None
        }
    }

    /// Those of a set whose state is one of these.
    fn those_that_are(&self, set: Set, states: &[State]) -> Set {
        let running = self.running.iter().enumerate();
        running.fold(0, |found, (i, running)| match running {
            Some(running) if set & 1 << i != 0 && states.contains(&running.state) => found | 1 << i,
            _ => found,
        })
    }

    /// Also returns which others end with it.
    fn decide_stop(&mut self, i: usize) -> (Answer, Set, Option<Asked>) {
        if let Some(refusal) = self.must_run(i) {
            return (refusal, 0, None);
        }
        // One that waits for a user has nothing to stop, and the list says so.
        if self.running(i).state == State::Stopped || !self.may_run(i) {
            return (Answer::NotRunning, 0, None);
        }
        let needing = needing(self.services, i);
        let running = self.those_that_are(Set::MAX, &[State::Starting, State::Ready]);
        if !can_start_again(self.services, running & !needing) {
            return (Answer::LastShell, 0, None);
        }
        let others = running & needing & !(1 << i);
        (Answer::Done, others, Some(Asked::Stop(i, needing)))
    }

    /// Also returns which stopped ones it has to wait for.
    fn decide_start(&mut self, i: usize) -> (Answer, Set, Option<Asked>) {
        let running = *self.running(i);
        match running.state {
            _ if running.given_up => (Answer::GivenUp, 0, None),
            State::Starting | State::Ready => (Answer::Running, 0, None),
            State::Waiting => (Answer::Waiting, 0, None),
            State::Stopped => {
                let others = (0..self.services.len())
                    .filter(|j| *j != i && !are_partners(self.services, i, *j))
                    .filter(|j| needing(self.services, *j) & 1 << i != 0)
                    .fold(0, |others, j| others | 1 << j);
                let stopped = self.those_that_are(others, &[State::Stopped]);
                (Answer::Done, stopped, Some(Asked::Start(i)))
            }
        }
    }

    /// Ends a service until someone starts it. Those that need it end first, and wait for it.
    fn stop(&mut self, i: usize, needing: Set) -> Result<(), Error> {
        let name = self.services[i].name;
        // Those that use others mostly come after them.
        for j in (0..self.services.len()).rev() {
            if j == i || needing & 1 << j == 0 {
                continue;
            }
            if matches!(self.running(j).state, State::Starting | State::Ready) {
                self.end(j, Next::Wait, format_args!("it needs {name}"))?;
            }
            // What someone opened doesn't open again by itself.
            if self.services[j].keep == Keep::WhenAsked {
                self.running(j).state = State::Stopped;
            }
        }
        if matches!(self.running(i).state, State::Starting | State::Ready) {
            self.end(i, Next::Stop, format_args!("someone stopped it"))?;
        }
        let running = self.running(i);
        running.state = State::Stopped;
        running.held = true;
        Ok(())
    }

    /// Starts a stopped service once all that it uses are ready.
    fn start_again(&mut self, i: usize) {
        for i in self.opened_with(i).chain([i]) {
            let running = self.running(i);
            running.held = false;
            if running.state == State::Stopped && !running.given_up {
                running.state = State::Waiting;
                running.restarts = 0;
            }
        }
    }

    /// Whether a service may run with whoever is logged in now.
    fn may_run(&self, i: usize) -> bool {
        match self.services[i].when {
            When::Always | When::WithUser => true,
            When::LoggedIn if self.home_service() == Some(i) => self.is_home_encrypted(),
            When::LoggedIn => self.user.is_some(),
            When::LoggedOut => self.user.is_none(),
        }
    }

    fn is_home_encrypted(&self) -> bool {
        self.user.is_some_and(|user| user.is_encrypted)
    }

    /// Whether the accounts service runs, if there is one.
    fn knows_user(&self) -> bool {
        let mut services = self.services.iter().zip(&self.running);
        let accounts = services.find(|(s, _)| s.extras.contains(&Extra::Sessions));
        accounts.is_none_or(|(_, running)| running.is_some_and(|r| r.state == State::Ready))
    }

    /// The one that has a user's encrypted home.
    fn home_service(&self) -> Option<usize> {
        let mut services = self.services.iter();
        services.position(|service| service.extras.contains(&Extra::HomeKey))
    }

    /// Whether a service has something in the user's home from the one above.
    fn uses_home_service(&self, i: usize) -> bool {
        let mut extras = self.services[i].extras.iter();
        self.is_home_encrypted()
            && extras
                .any(|extra| matches!(extra, Extra::Directory(path, _) if in_home(path).is_some()))
    }

    /// Ends the login screen, and lets the user's services start.
    fn log_in(&mut self, user: User) -> Result<(), Error> {
        self.user = Some(user);
        self.lost_home = false;
        log!("init: {} is logged in", user.name.as_str());
        self.end_those_that_may_not_run()?;
        for (i, service) in self.services.iter().enumerate() {
            if service.when == When::WithUser
                && matches!(self.running(i).state, State::Starting | State::Ready)
            {
                self.end(i, Next::Restart, format_args!("a user logged in"))?;
                self.end_users(i, true, false)?;
            }
        }
        Ok(())
    }

    /// Ends all that works for the user, and all that could remember something of theirs.
    fn log_out(&mut self) -> Result<(), Error> {
        let Some(user) = self.user.take() else {
            return Ok(());
        };
        log!("init: {} logs out", user.name.as_str());
        // What someone opened doesn't open again by itself for the next one.
        for (i, service) in self.services.iter().enumerate().rev() {
            if service.keep != Keep::WhenAsked {
                continue;
            }
            if matches!(self.running(i).state, State::Starting | State::Ready) {
                self.end(i, Next::Stop, format_args!("nobody is logged in"))?;
            }
            self.running(i).state = State::Stopped;
        }
        self.end_those_that_may_not_run()?;
        for (i, service) in self.services.iter().enumerate() {
            if service.forgets && matches!(self.running(i).state, State::Starting | State::Ready) {
                self.end(i, Next::Restart, format_args!("a user logged out"))?;
                self.end_users(i, true, false)?;
            }
        }
        Ok(())
    }

    fn end_those_that_may_not_run(&mut self) -> Result<(), Error> {
        // Those that use others mostly come after them. The one with the home is last, because the
        // others can still have something to save there.
        let home = self.home_service();
        let others = (0..self.services.len()).rev().filter(|i| Some(*i) != home);
        for i in others.chain(home) {
            if !self.may_run(i) && matches!(self.running(i).state, State::Starting | State::Ready) {
                let why = match self.user {
                    Some(_) => "someone is logged in",
                    None => "nobody is logged in",
                };
                self.end(i, Next::Wait, format_args!("{why}"))?;
            }
        }
        Ok(())
    }

    /// Whether files could get lost if this service ended: the file service, and the
    /// drivers of its disks.
    fn keeps_files(&self, i: usize) -> bool {
        // A compositor gets as much time, but it has no files.
        let service = &self.services[i];
        let mut uses = self.services.iter().flat_map(|service| service.uses);
        let is_compositor =
            uses.any(|used| used.role == COMPOSITOR && used.provider == service.name);
        service.keep == Keep::AnsweringSlowly && !is_compositor
    }

    /// Whether this service gives all others their memory, so that they end with it.
    fn has_all_memory(&self, i: usize) -> bool {
        self.services[i].extras.contains(&Extra::AllMemory)
    }

    /// Whether this service's device only gets its reset from the restart. It may still finish
    /// something in memory that the service had, so everything has to be on the disk before the
    /// service ends.
    fn waits_for_restart(&self, i: usize) -> bool {
        self.devices[i].is_some_and(|device| device.waits_for_restart())
    }

    /// Ends all programs, waits until the disk has everything, and turns the computer off or
    /// restarts it. Only returns after an error.
    fn turn_off(&mut self, restart: bool) -> Result<(), Error> {
        log!("init: turning off");
        self.turning_off = true;
        let runs =
            |init: &mut Self, i| matches!(init.running(i).state, State::Starting | State::Ready);
        // Those that use others mostly come after them.
        let all = || (1..self.services.len()).rev();
        for i in all() {
            if runs(self, i)
                && !self.keeps_files(i)
                && !self.has_all_memory(i)
                && !self.waits_for_restart(i)
            {
                self.end(i, Next::Stop, format_args!("the computer turns off"))?;
            }
        }
        // They keep their files in the main file service.
        for i in all() {
            if runs(self, i) && self.home_service() == Some(i) {
                self.end(i, Next::Stop, format_args!("the computer turns off"))?;
            }
        }
        if let Some(i) = files_service(self.services)
            && self.running(i).state == State::Ready
        {
            self.save_files(i, "all files")?;
        }
        for i in all() {
            if runs(self, i) {
                self.end(i, Next::Stop, format_args!("the computer turns off"))?;
            }
        }
        if restart {
            log!("init: restarting the computer");
        }
        match &self.power {
            Some(power) if !restart => power::turn_off(power)?,
            power => power::restart(power.as_ref())?,
        }
        log!("init: it doesn't work, but it's safe to turn the computer off now");
        loop {
            rt::sleep(u64::from(CHECK_EVERY));
        }
    }

    /// Has a file service put everything on the disk. It does nothing else after that.
    fn save_files(&mut self, i: usize, what: &str) -> Result<(), Error> {
        let root = Endpoint(copy(self.running(i).endpoint, rights::SEND, files::ROOT)?);
        match files::sync(root, SAVED_WITHIN) {
            Ok(true) => {
                log!("init: {what} are on the disk");
            }
            Ok(false) => {
                log!("init: the disk failed, so the last changes could be lost");
            }
            Err(error) => {
                log!("init: the last changes could be lost: {error:?}");
            }
        }
        delete(root.0)
    }

    /// What every [`Extra::Opener`] opens. The place of one here is its number.
    fn openers(&self) -> impl Iterator<Item = &'static [&'static str]> + use<> {
        let extras = self.services.iter().flat_map(|service| service.extras);
        extras.filter_map(|extra| match extra {
            Extra::Opener(names) => Some(*names),
            _ => None,
        })
    }

    /// Starts a program because a service asked with this opener. It can't choose more
    /// than that.
    fn open(&mut self, opener: usize) {
        let services = self.services;
        let openable = self.openers().nth(opener).unwrap_or_default();
        let mut names = openable.iter();
        let stopped = names.find_map(|name| {
            let i = services.iter().position(|s| s.name == *name)?;
            let can_open = services[i].keep == Keep::WhenAsked && self.may_run(i);
            let mut both = self.opened_with(i).chain([i]);
            let is_held = both.any(|i| self.running(i).held);
            (can_open && !is_held && self.running(i).state == State::Stopped).then_some(i)
        });
        match stopped {
            Some(opened) => {
                self.running(opened).state = State::Waiting;
                for i in self.opened_with(opened) {
                    self.running(i).state = State::Waiting;
                }
            }
            None => {
                let first = openable.first().unwrap_or(&"nothing");
                log!("init: can't open any more like {first}");
            }
        }
    }

    /// Those that start and end together with service `i`, because they use it or the other
    /// way round.
    fn opened_with(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let services = self.services;
        (0..services.len()).filter(move |j| are_partners(services, i, *j))
    }

    /// Starts every service that waits for nothing any more, but only one with a program from
    /// `/usr`. Returns whether to come back at once, because there can be more to start.
    fn start_what_can(&mut self) -> Result<bool, Error> {
        let mut waits_for_login = false;
        for (i, service) in self.services.iter().enumerate() {
            let names_ready = i == 0 || self.state(self.services[0].name) == State::Ready;
            let mut uses = service.uses.iter();
            let uses_ready = uses.all(|u| self.state(u.provider) == State::Ready);
            let home_ready = !self.uses_home_service(i)
                || (self.home_service())
                    .is_none_or(|home| self.running(home).state == State::Ready);
            let waits = self.running(i).state == State::Waiting && self.may_run(i);
            let running = self.running(i);
            let paused = service.when == When::LoggedOut
                && running.restarts > MAX_RESTARTS
                && clock() - running.started < LOGIN_RETRY_AFTER;
            // It says at once who is there, if nobody has to log in.
            let user_known = service.when != When::WithUser || self.knows_user();
            let from_usr = self.programs[i].is_none();
            let ready = waits
                && user_known
                && names_ready
                && uses_ready
                && home_ready
                && !paused
                && (!from_usr || self.can_read_usr());
            // A login restarts these, and maybe the next call is one. Reading them twice takes long.
            if ready && from_usr && service.when == When::WithUser && !self.is_idle {
                waits_for_login = true;
                continue;
            }
            if ready && let Err(error) = self.start(i) {
                // The others may still be of use.
                log!("init: {} can't start: {error:?}", service.name);
                reset(self.running(i).region)?;
                self.end_account(i)?;
                if self.home_service() == Some(i) {
                    // Nothing else of the user's could start without it.
                    self.running(i).state = State::Waiting;
                    self.log_in_again()?;
                    return Ok(false);
                }
                self.running(i).state = State::Stopped;
                self.end_partners(i)?;
            }
            if ready && from_usr && self.running(i).state != State::Waiting {
                return Ok(true);
            }
        }
        Ok(waits_for_login)
    }

    /// Whether the file service and all that it needs are ready.
    fn can_read_usr(&self) -> bool {
        let Some(files) = files_service(self.services) else {
            return false;
        };
        if clock() < self.usr_busy_until {
            return false;
        }
        let mut services = self.running.iter().flatten().enumerate();
        services.all(|(i, running)| {
            needing(self.services, i) & 1 << files == 0 || running.state == State::Ready
        })
    }

    /// Loads the program of service `i`. Returns nothing if that can only work later.
    fn load(&mut self, i: usize) -> Result<Option<Child>, LoadError> {
        let region = self.running(i).region;
        if let Some(program) = self.programs[i] {
            return Child::load(init::SPACE, region, program).map(Some);
        }
        let name = self.services[i].loaded.expect("the others are in memory");
        let files = files_service(self.services).expect("checked before");
        let root = copy(self.running(files).endpoint, rights::SEND, files::ROOT)?;
        let child = self.usr.load(Endpoint(root), region, name);
        delete(root)?;
        match child {
            Ok(child) => Ok(Some(child)),
            Err(Problem::Later) => {
                log!("init: the files are too busy for {name}, trying again");
                self.usr_busy_until = clock() + 3 * u64::from(CHECK_EVERY);
                Ok(None)
            }
            Err(Problem::Missing) => {
                log!("init: there is no {name} in /usr/libexec or /usr/bin");
                Err(LoadError::Unreadable)
            }
            Err(Problem::Unreadable(why)) => {
                log!("init: {name} in /usr can't be read: {why:?}");
                Err(LoadError::Unreadable)
            }
            Err(Problem::Load(error)) => Err(error),
        }
    }

    fn start(&mut self, i: usize) -> Result<(), LoadError> {
        let service = &self.services[i];
        let Running {
            region, endpoint, ..
        } = *self.running(i);
        let Some(grants) = self.ask_for_grants(i)? else {
            // The service that has them just ended. This one waits for the next.
            return Ok(());
        };
        if let Some(device) = &self.devices[i] {
            // The firmware may have used it.
            if !device.stop()? {
                log!("init: the device of {} doesn't stop", service.name);
                self.running(i).state = State::Stopped;
                return Ok(());
            }
            device.allow(device.line.is_some())?;
        }
        let Some(child) = self.load(i)? else {
            for grant in grants.into_iter().flatten() {
                delete(grant)?;
            }
            reset(region)?;
            self.end_account(i)?;
            return Ok(());
        };
        // What `rt::service` expects, in this order.
        let names = self.running(0).endpoint;
        child.grant(names, rights::SEND, client_badge(i))?;
        child.grant(self.events, rights::SEND, 1 << (READY + i))?;
        child.grant(endpoint, rights::RECV, 0)?;
        let mut page = Builder::new();
        let mut fits = page.argument(service.name);
        fits = fits.and(page.capability(shell::NAMES, rt::service::NAMES.0));
        for (name, value) in service.environment {
            let is_in_home = value.split(':').any(|part| part.starts_with("~/"));
            if !is_in_home {
                fits = fits.and(page.variable(name, value));
            } else if self.user.is_some() {
                // Only those are short.
                let value = full_paths(self.user, value).map_err(|_| Full);
                fits = fits.and(value.and_then(|value| page.variable(name, value.as_str())));
            }
        }
        if self.lost_home && service.when == When::LoggedOut {
            fits = fits.and(page.variable(accounts::LOST_HOME, "1"));
        }
        let user = self
            .user
            .filter(|_| matches!(service.when, When::LoggedIn | When::WithUser));
        if let Some(user) = &user {
            let home = full_path(self.user, "~");
            let mut number = Text::EMPTY;
            fits = fits.and(write!(number, "{}", user.number).map_err(|_| Full));
            for (name, value) in [
                ("HOME", home.as_str()),
                ("USER", user.name.as_str()),
                ("USER_ID", number.as_str()),
                ("PWD", home.as_str()),
            ] {
                fits = fits.and(page.variable(name, value));
            }
            if user.used_recovery {
                fits = fits.and(page.variable(accounts::USED_RECOVERY, "1"));
            }
        }
        // Drivers have no use for it.
        let zone = str::from_utf8(&self.zone[..self.zone_length]).unwrap_or_default();
        let sets_zone = service.environment.iter().any(|(name, _)| *name == "TZ");
        let has_use = user.is_some() || !service.environment.is_empty();
        if !zone.is_empty() && has_use && !sets_zone {
            fits = fits.and(page.variable("TZ", zone));
        }
        for (extra, granted) in service.extras.iter().zip(grants) {
            let result = self.grant_extra(i, child, granted, *extra, &mut page);
            fits = fits.and(result?);
        }
        fits.map_err(|Full| Error::TooLong)?;
        child.describe(init::SPACE, &page)?;
        let ended = copy(self.events, rights::SEND, 1 << (i % ENDED))?;
        watch(child.thread, ended)?;
        delete(ended)?;
        set_urgency(child.thread, service.urgency, init::URGENCY)?;
        child.start(service.argument)?;
        log!("init: started {}", service.name);

        child.forget_all_but_thread()?;
        let running = self.running(i);
        running.thread = child.thread;
        running.started = clock();
        running.missed = 0;
        // Programs that get their window like this are made for a shell, and don't say when
        // they're ready.
        running.state = match service.extras.contains(&Extra::Window) {
            true => State::Ready,
            false => State::Starting,
        };
        Ok(())
    }

    /// Asks the services that have files, the internet and memory for what a program gets of
    /// those, in the places of its extras. Returns nothing if one doesn't answer.
    fn ask_for_grants(&mut self, i: usize) -> Result<Option<[Option<u64>; MAX_EXTRAS]>, Error> {
        let service = &self.services[i];
        let mut grants = [None; MAX_EXTRAS];
        let mut result = Ok(());
        for (extra, place) in service.extras.iter().zip(&mut grants) {
            let (role, root) = match extra {
                Extra::Directory(path, _) if in_home(path).is_some() && self.user.is_none() => {
                    continue;
                }
                Extra::Directory(..) => (FILES, files::ROOT),
                Extra::Network(_) => (NETWORK, network::ROOT),
                Extra::Pool => (MEMORY, pool::ROOT),
                _ => continue,
            };
            let mut uses = service.uses.iter();
            let used = uses.find(|used| used.role == role).expect("checked before");
            let provider = self.services.iter().position(|s| s.name == used.provider);
            let provider = match extra {
                Extra::Directory(path, _)
                    if in_home(path).is_some() && self.is_home_encrypted() =>
                {
                    let home = self.home_service();
                    if home.is_none() {
                        log!("init: this system can't open an encrypted home");
                        continue;
                    }
                    home
                }
                _ => provider,
            };
            let provider = self.running(provider.expect("checked before")).endpoint;
            let root = Endpoint(copy(provider, rights::SEND, root)?);
            let granted = match *extra {
                Extra::Directory(path, rights) => {
                    let path = full_path(self.user, path);
                    files::grant(root, path.as_str(), rights, ANSWER_WITHIN)
                }
                Extra::Network(rules) => network::grant(root, rules, ANSWER_WITHIN),
                Extra::Pool => {
                    let opened = Account(root.0).open_within(pool::NO_LIMIT, Some(ANSWER_WITHIN));
                    opened.map(|Opened { account, number }| {
                        self.running(i).account = Some(number);
                        Some(account.0)
                    })
                }
                _ => Ok(None),
            };
            delete(root.0)?;
            match granted {
                Ok(granted) => *place = granted,
                Err(error) => {
                    result = Err(error);
                    break;
                }
            }
            match *extra {
                _ if place.is_some() => {}
                Extra::Directory(path, _) => {
                    log!("init: there is no {path} for {}", service.name);
                }
                Extra::Network(rules) => {
                    log!("init: there is no network {rules:?} for {}", service.name);
                }
                _ => {}
            }
        }
        if result.is_err() {
            for grant in grants.into_iter().flatten() {
                delete(grant)?;
            }
            self.end_account(i)?;
        }
        match result {
            Ok(()) => Ok(Some(grants)),
            Err(Error::Disconnected | Error::TimedOut) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The endpoint of the one that plays a role for service `i`.
    fn provider(&self, i: usize, role: &str) -> u64 {
        let mut uses = self.services[i].uses.iter();
        let used = uses.find(|used| used.role == role).expect("checked before");
        let provider = self.services.iter().position(|s| s.name == used.provider);
        let provider = self.running[provider.expect("checked before")];
        provider.expect("every service has one").endpoint
    }

    /// Tells the picker about service `i`, by the name of its program, and returns the
    /// connection for it. If the picker doesn't answer, the program has to do without.
    fn introduce(&self, i: usize, region: u64) -> Result<Option<u64>, Error> {
        let service = &self.services[i];
        let picker = copy(
            self.provider(i, PICKER),
            rights::SEND | rights::GRANT,
            rt::picker::MAY_INTRODUCE,
        )?;
        let name = service.loaded.unwrap_or(service.name);
        let connection = rt::picker::introduce(Endpoint(picker), name, false, region);
        delete(picker)?;
        // What init starts asks the picker itself, and not the portal, so nobody needs the number.
        Ok(connection.ok().map(|(connection, _)| connection))
    }

    /// Ends what a service has in the pool, if it has anything, and the programs that it
    /// started. Returns whether something still uses some of that memory.
    fn end_account(&mut self, i: usize) -> Result<bool, Error> {
        match self.running(i).account.take() {
            Some(number) => self.ask_pool(|pool| pool.end_within(number, Some(ANSWER_WITHIN))),
            None => Ok(false),
        }
    }

    /// Whether something still uses memory whose account ended.
    fn is_pool_used(&mut self) -> Result<bool, Error> {
        self.ask_pool(|pool| pool.settle_within(ANSWER_WITHIN))
    }

    /// Returns whether the answer is that something still uses memory.
    fn ask_pool(&mut self, f: impl Fn(Account) -> Result<(), Error>) -> Result<bool, Error> {
        let mut provider = self.services.iter();
        let provider = provider
            .position(|service| service.extras.contains(&Extra::AllMemory))
            .expect("checked before");
        if self.running(provider).state != State::Ready {
            // Its memory goes back all at once.
            return Ok(false);
        }
        let root = copy(self.running(provider).endpoint, rights::SEND, pool::ROOT)?;
        let result = f(Account(root));
        delete(root)?;
        // With any other error, that service is about to end too.
        Ok(result == Err(Error::InUse))
    }

    /// Also writes down what the program's new handle is called, where its number
    /// isn't enough. That can fail to fit.
    fn grant_extra(
        &self,
        i: usize,
        child: Child,
        granted: Option<u64>,
        extra: Extra,
        page: &mut Builder,
    ) -> Result<Result<(), Full>, Error> {
        let Running {
            region, endpoint, ..
        } = self.running[i].expect("every service has one");
        let read_write = rights::READ | rights::WRITE;
        let mut introduced = false;
        let (handle, keep) = match extra {
            Extra::Log => (copy(init::LOG, rights::ALL, 0)?, rights::WRITE),
            Extra::Ports(first, last) => {
                (narrow(init::PORTS, first.into(), last.into())?, read_write)
            }
            Extra::Interrupt(line) => (
                narrow(init::INTERRUPTS, line.into(), line.into())?,
                rights::WRITE,
            ),
            Extra::Screen => (copy(init::SCREEN, rights::ALL, 0)?, read_write),
            Extra::OwnSpace => (copy(child.space, rights::ALL, 0)?, rights::WRITE),
            Extra::Memory(frames) => (make_region(region, frames)?, rights::WRITE),
            Extra::AllMemory => {
                let mut fits = Ok(());
                for memory in self.pool.into_iter().flatten() {
                    let handle = child.grant(memory, rights::WRITE, 0)?;
                    fits = fits.and(page.capability(shell::POOL_MEMORY, handle));
                }
                return Ok(fits);
            }
            Extra::File(wanted) => match self.files.find(wanted) {
                Some(file) => (copy(file, rights::ALL, 0)?, rights::READ | rights::GRANT),
                None => (copy(init::LOG, rights::GRANT, 0)?, 0),
            },
            Extra::Directory(..) | Extra::Network(_) | Extra::Pool => match granted {
                Some(granted) => (granted, rights::SEND | rights::GRANT),
                None => (copy(init::LOG, rights::GRANT, 0)?, 0),
            },
            Extra::Virtio(..) => match self.devices[i] {
                Some(Found { location, .. }) => {
                    let first = location.start / FRAME_SIZE;
                    let last = first + location.pages - 1;
                    (narrow(init::REGISTERS, first, last)?, read_write)
                }
                None => (copy(init::LOG, rights::GRANT, 0)?, 0),
            },
            Extra::VirtioInterrupt => match self.devices[i].and_then(|device| device.line) {
                Some(line) => (
                    narrow(init::INTERRUPTS, line.into(), line.into())?,
                    rights::WRITE,
                ),
                None => (copy(init::LOG, rights::GRANT, 0)?, 0),
            },
            Extra::Tpm => match self.tpm {
                Some(page) => (narrow(init::REGISTERS, page, page)?, read_write),
                None => (copy(init::LOG, rights::GRANT, 0)?, 0),
            },
            Extra::Dma => (copy(init::DMA, rights::ALL, 0)?, rights::READ),
            Extra::Services => (
                copy(self.list_frame, rights::ALL, 0)?,
                rights::READ | rights::GRANT,
            ),
            Extra::Restart => (
                copy(self.calls, rights::ALL, MAY_RESTART)?,
                rights::SEND | rights::GRANT,
            ),
            Extra::Stop => (
                copy(self.calls, rights::ALL, MAY_STOP)?,
                rights::SEND | rights::GRANT,
            ),
            Extra::Power => (
                copy(self.calls, rights::ALL, MAY_TURN_OFF)?,
                rights::SEND | rights::GRANT,
            ),
            Extra::Sound | Extra::Picker | Extra::AskForOthers => {
                let (role, badge) = match extra {
                    Extra::Sound => (SOUND, rt::sound::MAY_PLAY),
                    Extra::AskForOthers => (PICKER, rt::picker::MAY_ASK_FOR),
                    _ => (PICKER, rt::picker::MAY_INTRODUCE),
                };
                let keep = rights::SEND | rights::GRANT;
                (copy(self.provider(i, role), keep, badge)?, keep)
            }
            Extra::Accounts
            | Extra::LogIn
            | Extra::Confirm
            | Extra::Approvals
            | Extra::LogOut
            | Extra::HomeKey => {
                let badge = match extra {
                    Extra::Accounts => accounts::FOR_USER,
                    Extra::LogIn => accounts::LOGIN_SCREEN,
                    Extra::LogOut => accounts::SESSION,
                    Extra::Approvals => accounts::PROGRAMS,
                    Extra::HomeKey => accounts::HOME,
                    _ => accounts::PROMPT,
                };
                let keep = rights::SEND | rights::GRANT;
                (copy(self.provider(i, ACCOUNTS), keep, badge)?, keep)
            }
            Extra::Sessions => (copy(self.calls, rights::ALL, MAY_LOG_IN)?, rights::SEND),
            Extra::Drives(role) => (
                copy(self.provider(i, role), rights::SEND | rights::GRANT, DRIVER)?,
                rights::SEND,
            ),
            Extra::Bus(rules) => {
                let keep = rights::SEND | rights::GRANT;
                let bus = copy(self.provider(i, BUS), keep, rt::bus::ROOT)?;
                let connection = rt::bus::introduce(Endpoint(bus), Some(rules), None, region);
                delete(bus)?;
                match connection {
                    Ok(connection) => {
                        introduced = true;
                        (connection, keep)
                    }
                    Err(_) => {
                        log!("init: {} isn't on the bus", self.services[i].name);
                        (copy(init::LOG, rights::GRANT, 0)?, 0)
                    }
                }
            }
            Extra::AskForFiles => match self.introduce(i, region)? {
                Some(connection) => {
                    introduced = true;
                    (connection, rights::SEND)
                }
                None => (copy(init::LOG, rights::GRANT, 0)?, 0),
            },
            Extra::Window => (
                copy(self.provider(i, COMPOSITOR), rights::ALL, client_badge(i))?,
                rights::SEND,
            ),
            Extra::OwnEndpoint => (
                copy(endpoint, rights::ALL, 0)?,
                rights::SEND | rights::GRANT,
            ),
            Extra::Calls(name) => {
                let called = self.services.iter().position(|s| s.name == name);
                let called = self.running[called.expect("checked before")];
                let endpoint = called.expect("every service has one").endpoint;
                let badge = client_badge(i);
                let all = rights::SEND | rights::GRANT;
                // A shell hands it to those in the terminals that it opens.
                let keep = match name {
                    PERMISSIONS | UPDATES | HATPAKS => all,
                    _ => rights::SEND,
                };
                (copy(endpoint, all, badge)?, keep)
            }
            Extra::Gpu(name) | Extra::Volume(name) => {
                let called = self.services.iter().position(|s| s.name == name);
                let called = self.running[called.expect("checked before")];
                let endpoint = called.expect("every service has one").endpoint;
                let both = rights::SEND | rights::GRANT;
                let (badge, keep) = match extra {
                    Extra::Gpu(_) => (rt::gpu3d::MAY_DRAW, both),
                    // Nobody can hand it on.
                    _ => (rt::sound::MAY_CHANGE, rights::SEND),
                };
                (copy(endpoint, both, badge)?, keep)
            }
            Extra::Opener(names) => {
                // One with the same names does the same, so it doesn't matter which it is.
                let opener = self.openers().position(|other| other == names);
                let badge = 1 << (ASKS + opener.expect("it's in the list"));
                (copy(self.events, rights::ALL, badge)?, rights::SEND)
            }
        };
        let new = child.grant(handle, keep, 0)?;
        delete(handle)?;
        let name = match extra {
            Extra::OwnSpace => shell::SPACE,
            Extra::Log => shell::LOG,
            Extra::Memory(_) => shell::MEMORY,
            Extra::Pool if granted.is_some() => shell::POOL,
            Extra::OwnEndpoint => shell::ENDPOINT,
            Extra::Services => shell::SERVICES,
            Extra::Restart => shell::RESTART,
            Extra::Stop => shell::STOP,
            Extra::Power => shell::POWER,
            Extra::Directory(path, _) if granted.is_some() => {
                return Ok(page.capability(full_path(self.user, path).as_str(), new));
            }
            Extra::Network(_) if granted.is_some() => shell::NETWORK,
            Extra::Accounts | Extra::LogIn | Extra::Confirm | Extra::Approvals | Extra::LogOut => {
                shell::ACCOUNTS
            }
            Extra::Sessions => shell::SESSIONS,
            Extra::Sound => shell::SOUND,
            Extra::Gpu(_) => shell::GPU,
            Extra::Volume(_) => shell::VOLUME,
            Extra::Picker | Extra::AskForOthers => shell::PICKER,
            Extra::AskForFiles if introduced => shell::PICKER,
            Extra::Bus(_) if introduced => shell::BUS,
            Extra::Window => shell::COMPOSITOR,
            Extra::Calls(PERMISSIONS) => shell::PERMISSIONS,
            Extra::Calls(name) if name == services::SCREEN_DRIVER.name => shell::SCREEN,
            Extra::Calls(UPDATES) => shell::SYSTEM,
            Extra::Calls(HATPAKS) => shell::HATPAKS,
            Extra::Calls(TPM) => shell::TPM,
            Extra::Tpm => {
                let Some(number) = self.tpm else {
                    return Ok(Ok(()));
                };
                let mut text = Text::EMPTY;
                let written = write!(text, "{number}").map_err(|_| Full);
                let name = rt::tpm::REGISTERS_PAGE;
                return Ok(written.and_then(|()| page.variable(name, text.as_str())));
            }
            Extra::Virtio(..) => {
                let Some(Found { location, .. }) = self.devices[i] else {
                    return Ok(Ok(()));
                };
                let mut text = Text::EMPTY;
                let written = write!(text, "{location}").map_err(|_| Full);
                return Ok(written.and_then(|()| page.variable(LOCATION, text.as_str())));
            }
            _ => return Ok(Ok(())),
        };
        Ok(page.capability(name, new))
    }

    /// Restarts one service that stopped answering, if there is any.
    fn check_services(&mut self) -> Result<(), Error> {
        for i in 0..self.services.len() {
            // The calls take time, so first look at what else happened.
            if self.replace_if_stuck(i)? {
                break;
            }
        }
        Ok(())
    }

    /// Returns whether it had to restart a service, which can be one that this
    /// one waits for. Also says so if that one only needs more time.
    fn replace_if_stuck(&mut self, i: usize) -> Result<bool, Error> {
        let service = &self.services[i];
        let running = *self.running(i);
        let runs = matches!(running.state, State::Starting | State::Ready);
        // If it ended, there is an event for that.
        let answers = matches!(service.keep, Keep::Answering | Keep::AnsweringSlowly);
        if !answers || !runs || status(running.thread)? != Status::Running {
            return Ok(false);
        }
        if running.state == State::Starting {
            if clock() - running.started < READY_WITHIN {
                return Ok(false);
            }
        } else {
            let ping = Message {
                label: PING,
                ..Message::default()
            };
            let answer = Endpoint(running.endpoint).call_for(ping, ANSWER_WITHIN);
            if answer != Err(Error::TimedOut) {
                self.running(i).missed = 0;
                return Ok(false);
            }
            // It may only be waiting for another one.
            if i != 0 && self.replace_if_stuck(0)? {
                return Ok(true);
            }
            for used in service.uses {
                let provider = self.services.iter().position(|s| s.name == used.provider);
                if self.replace_if_stuck(provider.expect("checked before"))? {
                    return Ok(true);
                }
            }
        }
        if service.keep == Keep::AnsweringSlowly && running.missed < MAX_MISSED {
            self.running(i).missed += 1;
            return Ok(true);
        }
        self.clean_up(i, format_args!("it stopped answering"))?;
        Ok(true)
    }

    fn is_ready(&mut self, i: usize) -> Result<(), Error> {
        if self.running(i).state != State::Starting {
            // From a copy that init has already replaced.
            return Ok(());
        }
        self.running(i).state = State::Ready;
        log!("init: {} is ready", self.services[i].name);
        // A new name server knows nothing yet.
        match if i == 0 { self.register_all() } else { Ok(()) } {
            // It crashed. Its thread's end is the next event.
            Err(Error::Disconnected) => Ok(()),
            result => result,
        }
    }

    /// Tells the name server what each program may find.
    fn register_all(&mut self) -> Result<(), Error> {
        let admin = copy(self.running(0).endpoint, rights::SEND, names::ADMIN)?;
        for (client, service) in self.services.iter().enumerate() {
            for used in service.uses {
                let provider = self.services.iter().position(|s| s.name == used.provider);
                let provider = provider.expect("checked before");
                let keep = rights::SEND | rights::GRANT;
                let badge = client_badge(client);
                let endpoint = copy(self.running(provider).endpoint, keep, badge)?;
                names::register(Endpoint(admin), badge, used.role, endpoint, service.shares)?;
                delete(endpoint)?;
            }
        }
        names::complete(Endpoint(admin))?;
        delete(admin)
    }

    fn has_ended(&mut self, i: usize) -> Result<(), Error> {
        let running = *self.running(i);
        if !matches!(running.state, State::Starting | State::Ready) {
            return Ok(());
        }
        match status(running.thread)? {
            // Another service ended, or another copy that init has already replaced.
            Status::Running => Ok(()),
            how => self.clean_up(i, format_args!("{how:?}")),
        }
    }

    /// Frees what a program used, and starts it again if it should always run.
    fn clean_up(&mut self, i: usize, why: fmt::Arguments) -> Result<(), Error> {
        if self.home_service() == Some(i) {
            return self.lose_home(i, why);
        }
        let exited = status(self.running(i).thread)? == Status::Exited(0);
        let service = &self.services[i];
        let keep = service.keep;
        let running = self.running(i);
        if clock() - running.started >= FORGIVEN_AFTER {
            running.restarts = 0;
        }
        let next = match keep {
            Keep::Once | Keep::WhenAsked => Next::Stop,
            // Someone left the shell or closed the terminal. That's no crash.
            Keep::Running if exited => Next::Restart,
            _ if exited && service.takes_users_along => Next::Restart,
            _ if running.restarts >= MAX_RESTARTS && service.when != When::LoggedOut => {
                Next::GiveUp
            }
            _ => {
                running.restarts += 1;
                Next::Restart
            }
        };
        self.end(i, next, why)?;
        self.end_partners(i)
    }

    /// The encrypted home is gone, because its service ended by itself. Nobody has the key any
    /// more, so the user has to log in again.
    fn lose_home(&mut self, i: usize, why: fmt::Arguments) -> Result<(), Error> {
        self.end(i, Next::Wait, why)?;
        self.log_in_again()
    }

    /// Goes back to the login screen, which says that the home can't be used.
    fn log_in_again(&mut self) -> Result<(), Error> {
        self.log_out()?;
        self.lost_home = true;
        // A new one asks who is there, and hears that it's nobody.
        let mut services = self.services.iter();
        let accounts = services.position(|service| service.extras.contains(&Extra::Sessions));
        if let Some(accounts) = accounts
            && matches!(self.running(accounts).state, State::Starting | State::Ready)
        {
            let why = format_args!("the user has to log in again");
            self.end(accounts, Next::Restart, why)?;
        }
        Ok(())
    }

    /// Ends those that only run together with service `i`.
    fn end_partners(&mut self, i: usize) -> Result<(), Error> {
        for other in self.opened_with(i) {
            if matches!(self.running(other).state, State::Starting | State::Ready) {
                let name = self.services[i].name;
                self.end(other, Next::Stop, format_args!("{name} ended"))?;
            } else {
                self.running(other).state = State::Stopped;
            }
        }
        Ok(())
    }

    fn end(&mut self, i: usize, next: Next, why: fmt::Arguments) -> Result<(), Error> {
        let name = self.services[i].name;
        let running = *self.running(i);
        let has_home = self.home_service() == Some(i);
        if has_home && running.state == State::Ready && status(running.thread)? == Status::Running {
            self.save_files(i, "the files in the encrypted home")?;
        }
        let on_purpose = status(running.thread)? == Status::Exited(0);
        delete(running.thread)?;
        let stopped = match &self.devices[i] {
            Some(device) if self.turning_off && device.waits_for_restart() => {
                device.mute()?;
                true
            }
            Some(device) => device.stop()?,
            None => true,
        };
        if !stopped {
            // It could still write to the driver's memory, so nobody may get that again.
            reset(running.endpoint_region)?;
            self.running(i).state = State::Stopped;
            self.running(i).given_up = true;
            log!("init: giving up on {name}: its device doesn't stop");
            return Ok(());
        }
        let is_pool = self.services[i].extras.contains(&Extra::AllMemory);
        // First, because its other threads use its space, which is in its region. The space
        // uses what it has from the pool, so that can only go back afterwards.
        if is_pool {
            for memory in self.pool.into_iter().flatten() {
                let _ = reset(memory);
            }
        }
        let has_more = self.end_account(i)?;
        let result = reset(running.region);
        let shares_pool = has_more && self.is_pool_used()?;
        // Others may have its memory mapped, like the windows of a compositor. They
        // can't go on without it. The pool finds out by itself when that is over.
        if self.services[i].takes_users_along || shares_pool || result == Err(Error::InUse) {
            // First, because its users can use each other.
            self.running(i).state = State::Stopped;
            self.end_users(i, on_purpose, matches!(next, Next::Stop))?;
            match reset(running.region) {
                // The driver of a device that didn't stop still has some of it, and the
                // device could write there.
                Err(Error::InUse) if !is_pool => {
                    reset(running.endpoint_region)?;
                    self.running(i).given_up = true;
                    log!("init: giving up on {name}: something still uses its memory");
                    return Ok(());
                }
                result => result?,
            }
        } else {
            result?;
        }
        if has_home {
            wipe(running.region)?;
        }
        if is_pool {
            // The next one starts with everything. All programs that used any are gone.
            for memory in self.pool.into_iter().flatten() {
                reset(memory)?;
            }
        }
        self.running(i).state = match next {
            Next::Restart | Next::Wait => State::Waiting,
            Next::Stop | Next::GiveUp => State::Stopped,
        };
        match next {
            Next::Restart => {
                log!("init: restarting {name}: {why}");
            }
            Next::Stop | Next::Wait => {
                log!("init: {name} finished: {why}");
            }
            Next::GiveUp => {
                // Nobody will answer any more, so let callers know.
                reset(running.endpoint_region)?;
                self.running(i).given_up = true;
                log!("init: giving up on {name}: {why}");
            }
        }
        Ok(())
    }

    /// Ends all programs that use a service.
    fn end_users(&mut self, i: usize, on_purpose: bool, stops: bool) -> Result<(), Error> {
        let provider = self.services[i].name;
        for (user, service) in self.services.iter().enumerate() {
            let state = self.running(user).state;
            if matches!(state, State::Starting | State::Ready)
                && (service.uses.iter().any(|used| used.provider == provider)
                    || self.home_service() == Some(i) && self.uses_home_service(user))
            {
                let next = match service.keep {
                    Keep::Once if on_purpose => Next::Stop,
                    Keep::WhenAsked if stops => Next::Stop,
                    // That's not its fault, and even one that runs once hasn't
                    // finished.
                    _ => Next::Restart,
                };
                self.end(user, next, format_args!("it used {provider}"))?;
            }
        }
        Ok(())
    }
}

/// Overwrites all of a region with zeros. Nothing may be in there. The kernel does that with
/// every frame that a program gets, but until then, what was there stays in the computer's
/// memory. For the key of a home, that's too long.
fn wipe(region: u64) -> Result<(), Error> {
    loop {
        match make(region, kind::FRAME) {
            Ok(frame) => delete(frame)?,
            Err(Error::OutOfMemory) => return reset(region),
            Err(error) => return Err(error),
        }
    }
}

/// A short text.
struct Text {
    bytes: [u8; 100],
    length: usize,
}

impl Text {
    const EMPTY: Self = Self {
        bytes: [0; 100],
        length: 0,
    };

    fn as_str(&self) -> &str {
        str::from_utf8(&self.bytes[..self.length]).expect("only whole strings were added")
    }
}

impl Write for Text {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.length + text.len();
        let place = self.bytes.get_mut(self.length..end).ok_or(fmt::Error)?;
        place.copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}

/// Where a directory from the service list is, with this user logged in.
fn full_path(user: Option<User>, path: &str) -> Text {
    let mut text = Text::EMPTY;
    // If it doesn't fit, the part that does is too long for the file service, too.
    let _ = match (in_home(path), user) {
        (Some(rest), Some(user)) => {
            write!(text, "{}/{}{rest}", files::HOMES, user.name.as_str())
        }
        _ => text.write_str(path),
    };
    text
}

/// The same for several, with a `:` between them.
fn full_paths(user: Option<User>, paths: &str) -> Result<Text, fmt::Error> {
    let mut text = Text::EMPTY;
    for (i, path) in paths.split(':').enumerate() {
        if i > 0 {
            text.write_str(":")?;
        }
        text.write_str(full_path(user, path).as_str())?;
    }
    Ok(text)
}

/// The files that were loaded with the kernel.
#[derive(Clone, Copy)]
struct Files {
    names: [[u8; abi::FILE_NAME]; MAX_FILES],
    first: u64,
    /// For the page tables that init needs to read some of them.
    memory: u64,
}

impl Files {
    /// The files come after the regions.
    fn new(regions: u64, count: u64) -> Result<Self, Error> {
        let first = init::FIRST_REGION + regions;
        let handles = first..first + count;
        let memory = make_first_region(regions, FILE_TABLES)?;
        let mut files = Self {
            names: [[0; abi::FILE_NAME]; MAX_FILES],
            first: handles.start,
            memory,
        };
        for (name, handle) in files.names.iter_mut().zip(handles) {
            *name = object::file(handle)?.1;
        }
        Ok(files)
    }

    fn position(&self, wanted: &str) -> Option<usize> {
        self.names.iter().position(|text| name(text) == wanted)
    }

    fn find(&self, wanted: &str) -> Option<u64> {
        self.position(wanted).map(|i| self.first + i as u64)
    }
}

/// The part before the zeros.
fn name(bytes: &[u8]) -> &str {
    let length = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    str::from_utf8(&bytes[..length]).unwrap_or("")
}
