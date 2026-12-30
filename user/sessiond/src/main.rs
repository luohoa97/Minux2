//! The service that desktops ask to turn the computer off, to log out and so on. They do that
//! as on other systems, over D-Bus with the words of systemd-logind, which `core` explains.
//!
//! It does none of that itself. It holds two capabilities: one to ask init to turn the
//! computer off or restart it, and one to ask the service for accounts who is logged in and to
//! log them out. Who may ask this one is up to the bus: a program needs the line
//! `bus talk org.freedesktop.login1` in its file of needs.

#![no_std]
#![no_main]

extern crate alloc;

use abi::{Error, kind};
use alloc::vec::Vec;
use core::num::NonZeroU32;
use rt::{
    Endpoint, Log, Notification,
    accounts::{self, Accounts},
    bus::Connection,
    object::make,
    service::{self, EXTRAS},
    services::{Answer, CAN_POWER_OFF, POWER_OFF, REBOOT, power},
    shell::{ACCOUNTS, BUS, MEMORY, POWER, SPACE},
    start::capability,
};
use sessiond_core::{Computer, Link, Person, Refused, Service};

rt::entry!(main);

/// What init's service list grants first. This finds the rest by name.
const LOG: Log = Log(EXTRAS);
/// What the bus sets in the notification.
const NEWS: u64 = 1;
/// How often to look whether the bus is still there, in milliseconds.
const CHECK_EVERY: NonZeroU32 = NonZeroU32::new(5000).unwrap();

/// The argument in the service list says whether the desktop has a lock screen.
fn main(can_lock: usize) -> u64 {
    match run(can_lock != 0) {
        Ok(never) => match never {},
        Err(error) => {
            let _ = LOG.line(format_args!("sessiond: can't go on: {error:?}"));
            1
        }
    }
}

struct Others {
    init: Endpoint,
    accounts: Accounts,
}

impl Others {
    fn ask_init(&self, label: u64) -> Result<(), Refused> {
        match power(self.init, label) {
            Ok(Answer::Done) => Ok(()),
            _ => Err(Refused),
        }
    }
}

impl Computer for Others {
    fn here(&mut self) -> Option<Person> {
        let (user, login) = self.accounts.here().ok()??;
        Some(Person {
            name: user.name.as_str().into(),
            number: user.number,
            login,
        })
    }

    fn can_power_off(&mut self) -> bool {
        self.ask_init(CAN_POWER_OFF).is_ok()
    }

    fn power_off(&mut self) -> Result<(), Refused> {
        let _ = LOG.line(format_args!("sessiond: a program turns the computer off"));
        self.ask_init(POWER_OFF)
    }

    fn reboot(&mut self) -> Result<(), Refused> {
        let _ = LOG.line(format_args!("sessiond: a program restarts the computer"));
        self.ask_init(REBOOT)
    }

    fn log_out(&mut self) -> Result<(), Refused> {
        let _ = LOG.line(format_args!("sessiond: a program logs the user out"));
        match self.accounts.log_out() {
            Ok(accounts::Answer::Done) => Ok(()),
            _ => Err(Refused),
        }
    }
}

fn run(can_lock: bool) -> Result<core::convert::Infallible, Error> {
    let memory = capability(MEMORY)?;
    // SAFETY: nothing called a C function yet, and there is one thread.
    unsafe { minux_libc::init(capability(SPACE)?, memory, |_| {}) }?;
    let mut others = Others {
        init: Endpoint(capability(POWER)?),
        accounts: Accounts(Endpoint(capability(ACCOUNTS)?)),
    };
    let news = Notification(make(memory, kind::NOTIFICATION)?);
    let bus = Connection::new(Endpoint(capability(BUS)?), news, NEWS);
    let bus = bus.map_err(|_| Error::Disconnected)?;
    let mut link = Link::default();
    let mut service = Service::new(can_lock);
    write(&bus, &link.start())?;
    let mut is_ready = false;
    loop {
        // If the bus ended, init starts this program again with a connection to the new one.
        let messages = link.take(&read(&bus)?).map_err(|_| Error::BadArgument)?;
        if link.is_named && !is_ready {
            is_ready = true;
            service::ready()?;
        }
        for message in messages {
            for answer in service.handle(&message, &mut others) {
                write(&bus, &link.pack(answer))?;
            }
        }
        match news.wait_for(CHECK_EVERY) {
            Ok(_) | Err(Error::TimedOut) => {}
            Err(error) => return Err(error),
        }
    }
}

fn write(bus: &Connection, bytes: &[u8]) -> Result<(), Error> {
    bus.write(bytes).map_err(|_| Error::Disconnected)
}

/// Returns all that is there. The bus has news again only after that.
fn read(bus: &Connection) -> Result<Vec<u8>, Error> {
    let mut all = Vec::new();
    loop {
        match bus.read().map_err(|_| Error::Disconnected)? {
            (_, 0) => return Ok(all),
            (bytes, count) => all.extend(&bytes[..count]),
        }
    }
}
