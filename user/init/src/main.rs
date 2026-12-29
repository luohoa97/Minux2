//! The first program. It starts every other one from the service list, gives each
//! only what the list says, and restarts services that crash.

#![no_std]
#![no_main]

mod pci;
mod services;

use abi::{Error, FRAME_SIZE, access, init, kind, rights};
use core::{
    fmt::{self, Write},
    num::NonZeroU32,
    ops::Range,
};
use pci::Found;
use rt::{
    Endpoint, Log, Message, Notification, clock, files,
    loader::{Child, LoadError, WINDOW, add_tables, map_whole_file},
    names, network,
    object::{self, Status, copy, delete, make, make_region, narrow, reset, status, watch},
    service::PING,
    services::{self as list, List, State},
    shell,
    start::{Builder, Full, Needs},
};
use services::{Extra, Keep, Service};
use virtio::LOCATION;

rt::entry!(main);

const LOG: Log = Log(init::LOG);

const MAX_SERVICES: usize = list::MAX;
/// How many extras a service can have.
const MAX_EXTRAS: usize = 16;
/// The role of the service that has the directories.
const FILES: &str = "files";
/// The role of the one that has the internet.
const NETWORK: &str = "network";
const SOUND: &str = "sound";
const PICKER: &str = "picker";
/// The role of the one that shows windows.
const COMPOSITOR: &str = "compositor";
/// How often a service may crash before init leaves it stopped.
const MAX_RESTARTS: u32 = 3;

/// How often init checks that every service still answers, in milliseconds.
const CHECK_EVERY: u32 = 1000;
/// How long a service may take to answer. One that works on a single request
/// for longer than this looks like it hangs.
const ANSWER_WITHIN: NonZeroU32 = NonZeroU32::new(3000).unwrap();
/// How often in a row one that may wait for a disk can miss that. If the computer
/// that runs the virtual machine is busy, a disk can take many seconds.
const MAX_MISSED: u32 = 20;
/// How long a service may take from its start until it's ready.
const READY_WITHIN: u64 = 10_000;

/// Bits of init's notification. Service `i` ended if bit `i` is set, and is
/// ready if bit `READY + i` is. Someone wants one of the services started that an
/// [`Extra::Opener`] names if bit `ASKS + i` is, where `i` is the first of them.
const READY: usize = 21;
const ASKS: usize = 42;
const _: () = assert!(MAX_SERVICES <= READY && ASKS + MAX_SERVICES <= 64);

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
}

struct Init {
    services: &'static [Service],
    /// The program file of each.
    programs: [&'static [u8]; MAX_SERVICES],
    running: [Option<Running>; MAX_SERVICES],
    events: u64,
    /// The files loaded with the kernel.
    files: Files,
    /// The device of each service that drives one.
    devices: [Option<Found>; MAX_SERVICES],
    /// What everyone who may see it can read about the services.
    list: &'static List,
    /// The frame with that.
    list_frame: u64,
}

/// The kernel accepts no more.
const MAX_FILES: usize = 32;

/// Where init reads some of the files, and how much room there is for each.
/// Nothing else uses addresses like that.
const FILES_START: u64 = 0x40_0000_0000;
const FILE_ROOM: u64 = 1 << 26;

const fn place(i: usize) -> u64 {
    FILES_START + i as u64 * FILE_ROOM
}

/// The lower half of the argument picks the service list. Init ends
/// when all programs that run once have, except with lists 0, 5, 9, 19, 21 and 26, which are for
/// people to watch.
fn main(argument: usize) -> u64 {
    let argument = argument as u64;
    let (files, regions, list) = (argument >> 48, argument >> 32 & 0xffff, argument as u32);
    let services = match list {
        0 => services::DESKTOP,
        9 => services::CONSOLE,
        21 => services::HEADLESS,
        22 => services::HEADLESS_ONCE,
        10 => services::ONE_WINDOW,
        11 => services::FRAGILE,
        12 => services::DESKTOP_ONCE,
        14 => services::TWO_SHELLS,
        1 => services::NORMAL,
        2 => services::CRASHES,
        4 | 5 => services::BLOOD,
        6 => services::HANGS,
        7 => services::TYPING,
        8 => services::ONE_SHELL,
        13 => services::WITH_FILES,
        15 => services::C_FILES,
        16 => services::WITH_DISK,
        17 => services::WITH_FRAGILE_DISK,
        18 => services::WESTON_ONCE,
        19 => services::WESTON_DESKTOP,
        26 => services::LABWC_DESKTOP,
        27 => services::LABWC_ONCE,
        28 => services::LABWC_RIGHTS,
        20 => services::WITH_DAMAGE,
        30 => services::WITH_NETWORK,
        31 => services::WITH_FRAGILE_NETWORK,
        32 => services::WITH_REAL_NETWORK,
        33 => services::ONLINE_ONCE,
        34 => services::C_NETWORK,
        35 => services::C_PROGRAMS,
        36 => services::C_PROGRAMS_WITH_THREADS,
        37 => services::ONLINE_WESTON_ONCE,
        39 => services::C_FONTS,
        38 => services::FISH_ONCE,
        23 => services::WITH_VERSIONS,
        24 => services::WITH_SOUND,
        25 => services::WITHOUT_SOUND,
        40 => services::WITH_BUSY_DISK,
        _ => services::CIRCLE,
    };
    if let Err(problem) = check(services) {
        log!("init: not starting anything: {problem}");
        return 1;
    }
    let result = Init::new(services, regions, files)
        .map_err(LoadError::from)
        .and_then(|mut init| init.run(!matches!(list, 0 | 5 | 9 | 19 | 21 | 26)));
    match result {
        Ok(()) => 0,
        Err(error) => {
            log!("init: {error:?}");
            1
        }
    }
}

/// Looks for mistakes in a service list.
fn check(services: &[Service]) -> Result<(), &'static str> {
    if services.len() > MAX_SERVICES {
        return Err("too many services");
    }
    if services.iter().any(|s| s.extras.len() > MAX_EXTRAS) {
        return Err("too many extras");
    }
    let find = |name| services.iter().position(|s| s.name == name);
    for (i, service) in services.iter().enumerate() {
        if find(service.name) != Some(i) {
            return Err("two services have the same name");
        }
        for (j, used) in service.uses.iter().enumerate() {
            if find(used.provider).is_none() {
                return Err("a service uses one that doesn't exist");
            }
            if service.uses[..j].iter().any(|u| u.role == used.role) {
                return Err("a role has two providers");
            }
        }
    }
    for service in services {
        for extra in service.extras {
            let Extra::Opener(names) = extra else {
                continue;
            };
            if names.is_empty() || !names.iter().all(|name| find(name).is_some()) {
                return Err("a service opens one that doesn't exist");
            }
        }
        let has = |role| service.uses.iter().any(|used| used.role == role);
        let wants_files = |extra: &Extra| matches!(extra, Extra::Directory(..));
        if !has(FILES) && service.extras.iter().any(wants_files) {
            return Err("a service has a directory, but doesn't use files");
        }
        let wants_network = |extra: &Extra| matches!(extra, Extra::Network(_));
        if !has(NETWORK) && service.extras.iter().any(wants_network) {
            return Err("a service has internet, but doesn't use the network");
        }
        if !has(SOUND) && service.extras.contains(&Extra::Sound) {
            return Err("a service may play sound, but doesn't use the sound service");
        }
        let needs_picker = [Extra::Picker, Extra::AskForFiles];
        if !has(PICKER) && needs_picker.iter().any(|e| service.extras.contains(e)) {
            return Err("a service has to do with the picker, but doesn't use it");
        }
        if !has(COMPOSITOR) && service.extras.contains(&Extra::Window) {
            return Err("a service has windows, but doesn't use a compositor");
        }
    }
    // Start them in theory, until nothing changes.
    let mut started = [false; MAX_SERVICES];
    for _ in services {
        for (i, service) in services.iter().enumerate() {
            let ready = |provider| find(provider).is_some_and(|p| started[p]);
            started[i] = service.uses.iter().all(|u| ready(u.provider));
        }
    }
    if started[..services.len()].contains(&false) {
        return Err("services wait for each other in a circle");
    }
    Ok(())
}

impl Init {
    fn new(services: &'static [Service], regions: u64, files: u64) -> Result<Self, Error> {
        // The rest is mostly for page tables to read programs, one for every 2 MB.
        let total = services.iter().map(|s| s.frames + 2).sum::<u64>() + 128;
        let memory = (init::FIRST_REGION..init::FIRST_REGION + regions)
            .find_map(|region| make_region(region, total).ok());
        let Some(memory) = memory else {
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
                region: make_region(memory, service.frames)?,
                endpoint_region,
                endpoint: make(endpoint_region, kind::ENDPOINT)?,
                thread: 0,
                started: 0,
                restarts: 0,
                missed: 0,
            });
        }
        let list_frame = make(memory, kind::FRAME)?;
        // SAFETY: it's a new frame, and nothing else here uses that page.
        let list = unsafe {
            object::map(init::SPACE, list_frame, list::ADDRESS, access::READ_WRITE)?;
            List::create(list::ADDRESS, services.iter().map(|s| s.name))
        };
        let first = init::FIRST_REGION + regions;
        let mut files = Files::new(first..first + files, memory)?;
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
        let mut programs = [&[][..]; MAX_SERVICES];
        for (i, service) in services.iter().enumerate() {
            programs[i] = match service.loaded {
                None => service.file,
                Some(name) => {
                    // Several can run the same one, and it only has to be there once.
                    let mut before = services[..i].iter().zip(programs);
                    if let Some((_, program)) = before.find(|(s, _)| s.loaded == Some(name)) {
                        programs[i] = program;
                        continue;
                    }
                    let Some(file) = files.find(name) else {
                        log!("init: this image was built without {name}");
                        return Err(Error::BadArgument);
                    };
                    // SAFETY: nothing else is there.
                    unsafe { map_whole_file(file, init::SPACE, memory, place(MAX_FILES + i)) }?
                }
            };
        }
        files.keep_only_extras(services)?;
        Ok(Self {
            services,
            programs,
            running,
            events: make(memory, kind::NOTIFICATION)?,
            files,
            devices,
            list,
            list_frame,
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

    fn run(&mut self, end: bool) -> Result<(), LoadError> {
        let mut next_check = clock() + u64::from(CHECK_EVERY);
        loop {
            self.start_what_can()?;
            for (i, running) in self.running.iter().flatten().enumerate() {
                self.list.update(i, running.state, running.restarts);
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
                self.check_services()?;
                next_check = clock() + u64::from(CHECK_EVERY);
                continue;
            }
            let left = NonZeroU32::new((next_check - now) as u32).expect("it's later than now");
            let events = match Notification(self.events).wait_for(left) {
                Err(Error::TimedOut) => continue,
                events => events?,
            };
            for i in 0..self.services.len() {
                if events & 1 << (READY + i) != 0 {
                    self.is_ready(i)?;
                }
                if events & 1 << i != 0 {
                    self.has_ended(i)?;
                }
                if events & 1 << (ASKS + i) != 0 {
                    self.open(i);
                }
            }
        }
    }

    /// Starts a program because a service asked with an opener for `first` and those after
    /// it. It can't choose more than that.
    fn open(&mut self, first: usize) {
        let services = self.services;
        let mut extras = services.iter().flat_map(|service| service.extras);
        let openable = extras.find_map(|extra| match extra {
            Extra::Opener(names) if names.first() == Some(&services[first].name) => Some(*names),
            _ => None,
        });
        let mut openable = openable.unwrap_or_default().iter();
        let stopped = openable.find_map(|name| {
            let i = services.iter().position(|s| s.name == *name)?;
            let can_open = services[i].keep == Keep::WhenAsked;
            (can_open && self.running(i).state == State::Stopped).then_some(i)
        });
        match stopped {
            Some(opened) => {
                self.running(opened).state = State::Waiting;
                for i in self.opened_with(opened) {
                    self.running(i).state = State::Waiting;
                }
            }
            None => {
                log!("init: can't open any more like {}", services[first].name);
            }
        }
    }

    /// Those that start and end together with service `i`, because they use it or the other
    /// way round.
    fn opened_with(&self, i: usize) -> impl Iterator<Item = usize> + use<> {
        let services = self.services;
        let uses = |a: &Service, b: &Service| a.uses.iter().any(|used| used.provider == b.name);
        let this = &services[i];
        (0..services.len()).filter(move |j| {
            let other = &services[*j];
            let both = this.keep == Keep::WhenAsked && other.keep == Keep::WhenAsked;
            both && (uses(this, other) || uses(other, this))
        })
    }

    /// Starts every service that waits for nothing any more.
    fn start_what_can(&mut self) -> Result<(), LoadError> {
        for (i, service) in self.services.iter().enumerate() {
            let names_ready = i == 0 || self.state(self.services[0].name) == State::Ready;
            let mut uses = service.uses.iter();
            let uses_ready = uses.all(|u| self.state(u.provider) == State::Ready);
            if self.running(i).state == State::Waiting && names_ready && uses_ready {
                self.start(i)?;
            }
        }
        Ok(())
    }

    fn start(&mut self, i: usize) -> Result<(), LoadError> {
        let service = &self.services[i];
        let Running {
            region, endpoint, ..
        } = *self.running(i);
        let Some(grants) = self.ask_for_grants(service)? else {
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
        let child = Child::load(init::SPACE, region, self.programs[i])?;
        // What `rt::service` expects, in this order.
        let names = self.running(0).endpoint;
        child.grant(names, rights::SEND, client_badge(i))?;
        child.grant(self.events, rights::SEND, 1 << (READY + i))?;
        child.grant(endpoint, rights::RECV, 0)?;
        let mut page = Builder::new();
        let mut fits = page.argument(service.name);
        fits = fits.and(page.capability(shell::NAMES, rt::service::NAMES.0));
        for (name, value) in service.environment {
            fits = fits.and(page.variable(name, value));
        }
        for (extra, granted) in service.extras.iter().zip(grants) {
            let result = self.grant_extra(i, child, granted, *extra, &mut page);
            fits = fits.and(result?);
        }
        fits.map_err(|Full| Error::TooLong)?;
        child.describe(init::SPACE, &page)?;
        let ended = copy(self.events, rights::SEND, 1 << i)?;
        watch(child.thread, ended)?;
        delete(ended)?;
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

    /// Asks the services that have files and the internet for what a program gets of
    /// those, in the places of its extras. Returns nothing if one doesn't answer.
    fn ask_for_grants(
        &mut self,
        service: &Service,
    ) -> Result<Option<[Option<u64>; MAX_EXTRAS]>, Error> {
        let mut grants = [None; MAX_EXTRAS];
        let mut result = Ok(());
        for (extra, place) in service.extras.iter().zip(&mut grants) {
            let (role, root) = match extra {
                Extra::Directory(..) => (FILES, files::ROOT),
                Extra::Network(_) => (NETWORK, network::ROOT),
                _ => continue,
            };
            let mut uses = service.uses.iter();
            let used = uses.find(|used| used.role == role).expect("checked before");
            let provider = self.services.iter().position(|s| s.name == used.provider);
            let provider = self.running(provider.expect("checked before")).endpoint;
            let root = Endpoint(copy(provider, rights::SEND, root)?);
            let granted = match *extra {
                Extra::Directory(path, rights) => files::grant(root, path, rights, ANSWER_WITHIN),
                Extra::Network(rules) => network::grant(root, rules, ANSWER_WITHIN),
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
        let connection = rt::picker::introduce(Endpoint(picker), name, region);
        delete(picker)?;
        Ok(connection.ok())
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
            Extra::Memory(frames) | Extra::ProgramMemory(frames) => {
                (make_region(region, frames)?, rights::WRITE)
            }
            Extra::File(wanted) => match self.files.find(wanted) {
                Some(file) => (copy(file, rights::ALL, 0)?, rights::READ | rights::GRANT),
                None => (copy(init::LOG, rights::GRANT, 0)?, 0),
            },
            Extra::Directory(..) | Extra::Network(_) => match granted {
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
            Extra::Dma => (copy(init::DMA, rights::ALL, 0)?, rights::READ),
            Extra::Services => (copy(self.list_frame, rights::ALL, 0)?, rights::READ),
            Extra::Sound | Extra::Picker => {
                let (role, badge) = match extra {
                    Extra::Sound => (SOUND, rt::sound::MAY_PLAY),
                    _ => (PICKER, rt::picker::MAY_INTRODUCE),
                };
                let keep = rights::SEND | rights::GRANT;
                (copy(self.provider(i, role), keep, badge)?, keep)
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
            Extra::Opener(names) => {
                let first = self.services.iter().position(|s| s.name == names[0]);
                let badge = 1 << (ASKS + first.expect("checked before"));
                (copy(self.events, rights::ALL, badge)?, rights::SEND)
            }
            Extra::Programs => {
                let mut fits = Ok(());
                for (file, name) in self.files.for_programs() {
                    let handle = child.grant(file, rights::READ | rights::GRANT, 0)?;
                    fits = fits.and(page.file(name, handle));
                }
                return Ok(fits);
            }
        };
        let new = child.grant(handle, keep, 0)?;
        delete(handle)?;
        let name = match extra {
            Extra::OwnSpace => shell::SPACE,
            Extra::Memory(_) => shell::MEMORY,
            Extra::ProgramMemory(_) => shell::PROGRAM_MEMORY,
            Extra::Services => shell::SERVICES,
            Extra::Directory(path, _) if granted.is_some() => path,
            Extra::Network(_) if granted.is_some() => shell::NETWORK,
            Extra::Sound => shell::SOUND,
            Extra::Picker => shell::PICKER,
            Extra::AskForFiles if introduced => shell::PICKER,
            Extra::Window => shell::COMPOSITOR,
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
            // Another copy ended, and init has already replaced that.
            Status::Running => Ok(()),
            how => self.clean_up(i, format_args!("{how:?}")),
        }
    }

    /// Frees what a program used, and starts it again if it should always run.
    fn clean_up(&mut self, i: usize, why: fmt::Arguments) -> Result<(), Error> {
        let exited = status(self.running(i).thread)? == Status::Exited(0);
        let service = &self.services[i];
        let keep = service.keep;
        let running = self.running(i);
        let next = match keep {
            Keep::Once | Keep::WhenAsked => Next::Stop,
            // Someone left the shell or closed the terminal. That's no crash.
            Keep::Running if exited => Next::Restart,
            _ if exited && service.takes_users_along => Next::Restart,
            _ if running.restarts == MAX_RESTARTS => Next::GiveUp,
            _ => {
                running.restarts += 1;
                Next::Restart
            }
        };
        self.end(i, next, why)?;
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
        let on_purpose = status(running.thread)? == Status::Exited(0);
        delete(running.thread)?;
        if let Some(device) = &self.devices[i]
            && !device.stop()?
        {
            // It could still write to the driver's memory, so nobody may get that again.
            reset(running.endpoint_region)?;
            self.running(i).state = State::Stopped;
            log!("init: giving up on {name}: its device doesn't stop");
            return Ok(());
        }
        let result = reset(running.region);
        // Others may have its memory mapped, like the windows of a compositor. They
        // can't go on without it.
        if self.services[i].takes_users_along || result == Err(Error::InUse) {
            // First, because its users can use each other.
            self.running(i).state = State::Stopped;
            self.end_users(i, on_purpose, matches!(next, Next::Stop))?;
            reset(running.region)?;
        } else {
            result?;
        }
        self.running(i).state = match next {
            Next::Restart => State::Waiting,
            Next::Stop | Next::GiveUp => State::Stopped,
        };
        match next {
            Next::Restart => {
                log!("init: restarting {name}: {why}");
            }
            Next::Stop => {
                log!("init: {name} finished: {why}");
            }
            Next::GiveUp => {
                // Nobody will answer any more, so let callers know.
                reset(running.endpoint_region)?;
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
                && service.uses.iter().any(|used| used.provider == provider)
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

/// Tells services and the name server which program calls. Never zero, which
/// would mean no badge.
const fn client_badge(i: usize) -> u64 {
    i as u64 + 1
}

/// The files that were loaded with the kernel.
struct Files {
    names: [[u8; abi::FILE_NAME]; MAX_FILES],
    first: u64,
    /// Which of them a shell needs: programs, what those need, and the files that
    /// say so. The others, like init itself, are nobody's business.
    for_programs: [bool; MAX_FILES],
}

impl Files {
    fn new(handles: Range<u64>, memory: u64) -> Result<Self, Error> {
        let mut files = Self {
            names: [[0; abi::FILE_NAME]; MAX_FILES],
            first: handles.start,
            for_programs: [false; MAX_FILES],
        };
        for (name, handle) in files.names.iter_mut().zip(handles) {
            *name = object::file(handle)?.1;
        }
        for i in 0..MAX_FILES {
            let names = files.names;
            let Some(program) = name(&names[i]).strip_suffix(shell::NEEDS) else {
                continue;
            };
            // SAFETY: nothing else is there.
            let text =
                unsafe { map_whole_file(files.first + i as u64, init::SPACE, memory, place(i)) }?;
            let text = str::from_utf8(text).unwrap_or("");
            let needs = match Needs::parse(text) {
                Ok(needs) => needs,
                Err(line) => {
                    log!(
                        "init: {program}{} makes no sense in line {line}",
                        shell::NEEDS
                    );
                    continue;
                }
            };
            files.for_programs[i] = true;
            for wanted in needs.files().chain([needs.program.unwrap_or(program)]) {
                match names.iter().position(|other| name(other) == wanted) {
                    Some(found) => files.for_programs[found] = true,
                    None => {
                        log!("init: {program} needs {wanted}, which isn't there");
                    }
                }
            }
        }
        Ok(files)
    }

    /// Gives up the files that nobody gets, once init has mapped its services' programs. A
    /// long list of services needs the handles.
    fn keep_only_extras(&mut self, services: &[Service]) -> Result<(), Error> {
        for (i, handle) in (0..MAX_FILES).zip(self.first..) {
            let file = name(&self.names[i]);
            let mut extras = services.iter().flat_map(|service| service.extras);
            let is_extra = extras.any(|extra| matches!(extra, Extra::File(name) if *name == file));
            if !file.is_empty() && !is_extra && !self.for_programs[i] {
                delete(handle)?;
                self.names[i] = [0; abi::FILE_NAME];
            }
        }
        Ok(())
    }

    fn find(&self, wanted: &str) -> Option<u64> {
        let mut all = (self.first..).zip(&self.names);
        all.find_map(|(handle, text)| (name(text) == wanted).then_some(handle))
    }

    /// Handles and names.
    fn for_programs(&self) -> impl Iterator<Item = (u64, &str)> {
        let all = (self.first..).zip(&self.names).zip(self.for_programs);
        all.filter(|(_, wanted)| *wanted)
            .map(|((handle, text), _)| (handle, name(text)))
    }
}

/// The part before the zeros.
fn name(bytes: &[u8]) -> &str {
    let length = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    str::from_utf8(&bytes[..length]).unwrap_or("")
}
