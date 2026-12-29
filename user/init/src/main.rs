//! The first program. It starts every other one from the service list, gives each
//! only what the list says, and restarts services that crash.

#![no_std]
#![no_main]

mod services;

use abi::{Error, init, kind, rights};
use rt::{
    Endpoint, Log, Notification,
    loader::{Child, LoadError, WINDOW, add_tables},
    names,
    object::{copy, delete, make, make_region, narrow, reset, status, watch},
};
use services::{Extra, Service};

rt::entry!(main);

const LOG: Log = Log(init::LOG);

const MAX_SERVICES: usize = 16;
/// How often a service may crash before init leaves it stopped.
const MAX_RESTARTS: u32 = 3;

/// Bits of init's notification. Service `i` ended if bit `i` is set, and is
/// ready if bit `READY + i` is.
const READY: usize = 32;

macro_rules! log {
    ($($arg:tt)*) => {
        // Without its log, init can still do its job.
        let _ = LOG.line(format_args!($($arg)*));
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Waiting,
    Starting,
    Ready,
    /// Ran once, or crashed too often.
    Stopped,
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
    restarts: u32,
}

struct Init {
    services: &'static [Service],
    running: [Option<Running>; MAX_SERVICES],
    events: u64,
}

/// The lower half of the argument picks the service list. Init ends
/// when all programs that run once have, except with lists 0 and 5, which are for
/// people to watch.
fn main(argument: usize) -> u64 {
    let (regions, list) = (argument as u64 >> 32, argument as u32);
    let services = match list {
        0 | 1 => services::NORMAL,
        2 => services::CRASHES,
        4 | 5 => services::BLOOD,
        _ => services::CIRCLE,
    };
    if let Err(problem) = check(services) {
        log!("init: not starting anything: {problem}");
        return 1;
    }
    let result = Init::new(services, regions)
        .map_err(LoadError::from)
        .and_then(|mut init| init.run(!matches!(list, 0 | 5)));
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
    fn new(services: &'static [Service], regions: u64) -> Result<Self, Error> {
        let total = services.iter().map(|s| s.frames + 2).sum::<u64>() + 16;
        let memory = (init::FIRST_REGION..init::FIRST_REGION + regions)
            .find_map(|region| make_region(region, total).ok())
            .ok_or(Error::OutOfMemory)?;
        add_tables(memory, init::SPACE, WINDOW)?;
        let mut running = [None; MAX_SERVICES];
        for (service, running) in services.iter().zip(&mut running) {
            let endpoint_region = make_region(memory, 2)?;
            *running = Some(Running {
                state: State::Waiting,
                region: make_region(memory, service.frames)?,
                endpoint_region,
                endpoint: make(endpoint_region, kind::ENDPOINT)?,
                thread: 0,
                restarts: 0,
            });
        }
        Ok(Self {
            services,
            running,
            events: make(memory, kind::NOTIFICATION)?,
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
        loop {
            self.start_what_can()?;
            let busy = |r: &Running| r.state != State::Stopped;
            let mut once = self.services.iter().zip(&self.running);
            let done = once.all(|(s, r)| s.restart || !r.as_ref().is_some_and(busy));
            // Also wait for services that crash whenever they start.
            let settled = self.running.iter().flatten();
            let settled = !settled.clone().any(|r| r.state == State::Starting);
            if end && done && settled {
                log!("init: all done");
                return Ok(());
            }
            let events = Notification(self.events).wait()?;
            for i in 0..self.services.len() {
                if events & 1 << (READY + i) != 0 {
                    self.is_ready(i)?;
                }
                if events & 1 << i != 0 {
                    self.has_ended(i)?;
                }
            }
        }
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
        let child = Child::load(init::SPACE, region, service.file)?;
        // What `rt::service` expects, in this order.
        let names = self.running(0).endpoint;
        child.grant(names, rights::SEND, client_badge(i))?;
        child.grant(self.events, rights::SEND, 1 << (READY + i))?;
        child.grant(endpoint, rights::RECV, 0)?;
        for extra in service.extras {
            grant_extra(child, region, *extra)?;
        }
        let ended = copy(self.events, rights::SEND, 1 << i)?;
        watch(child.thread, ended)?;
        delete(ended)?;
        child.start(service.argument)?;
        log!("init: started {}", service.name);

        delete(child.space)?;
        delete(child.capabilities)?;
        let running = self.running(i);
        running.thread = child.thread;
        running.state = State::Starting;
        Ok(())
    }

    fn is_ready(&mut self, i: usize) -> Result<(), Error> {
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
                names::register(Endpoint(admin), badge, used.role, endpoint)?;
                delete(endpoint)?;
            }
        }
        names::complete(Endpoint(admin))?;
        delete(admin)
    }

    /// Frees what a program used, and starts it again if it should always run.
    fn has_ended(&mut self, i: usize) -> Result<(), Error> {
        let service = &self.services[i];
        let running = self.running(i);
        let how = status(running.thread)?;
        delete(running.thread)?;
        reset(running.region)?;
        if !service.restart {
            running.state = State::Stopped;
            log!("init: {} finished: {how:?}", service.name);
        } else if running.restarts < MAX_RESTARTS {
            running.restarts += 1;
            running.state = State::Waiting;
            log!("init: restarting {}: {how:?}", service.name);
        } else {
            running.state = State::Stopped;
            // Nobody will answer any more, so let callers know.
            reset(running.endpoint_region)?;
            log!("init: giving up on {}: {how:?}", service.name);
        }
        Ok(())
    }
}

/// Tells services and the name server which program calls. Never zero, which
/// would mean no badge.
fn client_badge(i: usize) -> u64 {
    i as u64 + 1
}

fn grant_extra(child: Child, region: u64, extra: Extra) -> Result<(), Error> {
    let read_write = rights::READ | rights::WRITE;
    let (handle, keep) = match extra {
        Extra::Log => (copy(init::LOG, rights::ALL, 0)?, rights::WRITE),
        Extra::Ports(first, last) => (narrow(init::PORTS, first, last)?, read_write),
        Extra::Interrupt(line) => (narrow(init::INTERRUPTS, line, line)?, rights::WRITE),
        Extra::OwnSpace => (copy(child.space, rights::ALL, 0)?, rights::WRITE),
        Extra::Memory(frames) => (make_region(region, frames)?, rights::WRITE),
    };
    child.grant(handle, keep, 0)?;
    delete(handle)
}
