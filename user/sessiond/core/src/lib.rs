//! What the service for sessions answers. It speaks the part of systemd-logind's D-Bus
//! interface that desktops use, `org.freedesktop.login1`, so that their buttons work without
//! a change to each desktop.
//!
//! Nothing here does the work. A [`Computer`] passes each request to the one whose job it is:
//! init turns the computer off, and the service for accounts logs people out. What Minux
//! doesn't have, such as sleep, gets an honest answer: `na` to the question whether it's
//! possible, and an error for whoever tries it anyway.
//!
//! There is one seat, and one session while someone is logged in. The names of both are
//! always the same, because no program of a user is still there after they log out.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod interfaces;
mod link;
#[cfg(test)]
mod tests;

use alloc::{
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use bus_core::{
    value::Value,
    wire::{Kind, Message, NO_REPLY},
};
use interfaces::{INTROSPECTABLE, MANAGER, PEER, PROPERTIES, SEAT, SESSION, USER};

pub use link::{Broken, Link};

/// The name on the bus.
pub const NAME: &str = "org.freedesktop.login1";

const ROOT: &str = "/org/freedesktop/login1";
const SESSION_ID: &str = "1";
/// A path can't have a part that starts with a digit in logind, so it writes that one in
/// hexadecimal.
const SESSION_PATH: &str = "/org/freedesktop/login1/session/_31";
const SEAT_ID: &str = "seat0";
const SEAT_PATH: &str = "/org/freedesktop/login1/seat/seat0";

/// Who is logged in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub number: u32,
    /// Another one after each login.
    pub login: u64,
}

/// Those who do the work didn't.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused;

/// Passes requests on.
pub trait Computer {
    /// Nothing if nobody is logged in.
    fn here(&mut self) -> Option<Person>;
    fn can_power_off(&mut self) -> bool;
    fn power_off(&mut self) -> Result<(), Refused>;
    fn reboot(&mut self) -> Result<(), Refused>;
    fn log_out(&mut self) -> Result<(), Refused>;
}

/// An error, by its name on the bus and with a sentence for people.
#[derive(Debug)]
struct Problem(&'static str, String);

type Result<T, E = Problem> = core::result::Result<T, E>;

fn problem<T>(name: &'static str, why: &str) -> Result<T> {
    Err(Problem(name, why.into()))
}

fn unsupported<T>(why: &str) -> Result<T> {
    problem("org.freedesktop.DBus.Error.NotSupported", why)
}

fn invalid<T>(why: &str) -> Result<T> {
    problem("org.freedesktop.DBus.Error.InvalidArgs", why)
}

fn passed_on(result: Result<(), Refused>, what: &str) -> Result<Vec<Value>> {
    match result {
        Ok(()) => Ok(Vec::new()),
        Err(Refused) => problem(
            "org.freedesktop.DBus.Error.Failed",
            &format!("Minux couldn't {what}"),
        ),
    }
}

/// What a path stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Object {
    Manager,
    Seat,
    Session,
    User,
    /// Only has others below it.
    Directory,
}

impl Object {
    fn interface(self) -> Option<&'static str> {
        match self {
            Self::Manager => Some(MANAGER),
            Self::Seat => Some(SEAT),
            Self::Session => Some(SESSION),
            Self::User => Some(USER),
            Self::Directory => None,
        }
    }
}

fn user_path(number: u32) -> String {
    format!("{ROOT}/user/_{number}")
}

fn id_and_path(id: &str, path: &str) -> Value {
    Value::Structure(vec![Value::text(id), Value::path(path)])
}

fn is_session(id: &str) -> bool {
    // The same words as in logind. All mean the caller's.
    matches!(id, "" | "auto" | "self" | SESSION_ID)
}

/// Everything that this service remembers.
#[derive(Debug, Default)]
pub struct Service {
    /// Whether the desktop has a lock screen.
    can_lock: bool,
    /// Whether that said that the screen is locked, and in which login.
    locked: Option<u64>,
}

impl Service {
    pub fn new(can_lock: bool) -> Self {
        Self {
            can_lock,
            locked: None,
        }
    }

    /// Does what a message asks for, and returns what to send.
    pub fn handle(&mut self, message: &Message, computer: &mut impl Computer) -> Vec<Message> {
        if message.kind != Kind::Call {
            return Vec::new();
        }
        let mut signals = Vec::new();
        let result = self.call(message, computer, &mut signals);
        let mut all = Vec::new();
        if message.flags & NO_REPLY == 0 {
            let mut answer = match result {
                Ok(values) => values
                    .iter()
                    .fold(Message::new(Kind::Return), Message::with),
                Err(Problem(name, why)) => {
                    let mut answer = Message::new(Kind::Error);
                    answer.error = Some(name.into());
                    answer.with_strings(&[&why])
                }
            };
            answer.reply_to = Some(message.serial);
            answer.destination.clone_from(&message.sender);
            all.push(answer);
        }
        all.append(&mut signals);
        all
    }

    fn call(
        &mut self,
        message: &Message,
        computer: &mut impl Computer,
        signals: &mut Vec<Message>,
    ) -> Result<Vec<Value>> {
        let path = message.path.as_deref().unwrap_or_default();
        let member = message.member.as_deref().unwrap_or_default();
        let here = computer.here();
        let object = find(path, here.as_ref()).ok_or_else(|| {
            Problem(
                "org.freedesktop.DBus.Error.UnknownObject",
                format!("there is no {path}"),
            )
        })?;
        // Without an interface, the first one with such a method counts.
        let all = [
            object.interface(),
            Some(PROPERTIES),
            Some(INTROSPECTABLE),
            Some(PEER),
        ];
        let wanted = message.interface.as_deref();
        let mut found = all.into_iter().flatten().filter(|name| {
            wanted.is_none_or(|wanted| wanted == *name)
                && (object != Object::Directory || *name != PROPERTIES)
        });
        let method = found.find_map(|name| interfaces::method_of(name, member).map(|m| (name, m)));
        let Some((interface, method)) = method else {
            let why = format!("{path} has no method {member}");
            return Err(Problem("org.freedesktop.DBus.Error.UnknownMethod", why));
        };
        if message.signature != method.takes {
            return invalid(&format!("{member} takes ({})", method.takes));
        }
        match interface {
            PROPERTIES => self.properties(object, member, message, here.as_ref()),
            INTROSPECTABLE => {
                let text = interfaces::describe(path, object, here.as_ref());
                Ok(vec![Value::Text(text)])
            }
            PEER if member == "GetMachineId" => {
                unsupported("there is nothing to recognize this computer by")
            }
            PEER => Ok(Vec::new()),
            MANAGER => self.manager(member, message, here.as_ref(), computer),
            _ => self.others(object, member, message, here.as_ref(), computer, signals),
        }
    }

    fn manager(
        &mut self,
        member: &str,
        message: &Message,
        here: Option<&Person>,
        computer: &mut impl Computer,
    ) -> Result<Vec<Value>> {
        let text = message.text(0).map_or("", |(text, _)| text);
        let word = message.reader().u32().unwrap_or_default();
        let session = || Ok(vec![Value::path(SESSION_PATH)]);
        let nobody = || {
            problem(
                "org.freedesktop.login1.NoSuchSession",
                "nobody is logged in",
            )
        };
        match member {
            "GetSession" => match here {
                Some(_) if is_session(text) => session(),
                Some(_) => problem(
                    "org.freedesktop.login1.NoSuchSession",
                    &format!("there is no session {text}"),
                ),
                None => nobody(),
            },
            // All programs that can ask belong to it.
            "GetSessionByPID" => match here {
                Some(_) => session(),
                None => problem(
                    "org.freedesktop.login1.NoSessionForPID",
                    "nobody is logged in",
                ),
            },
            "GetUser" => match here {
                Some(person) if person.number == word => {
                    Ok(vec![Value::Path(user_path(person.number))])
                }
                _ => problem(
                    "org.freedesktop.login1.NoSuchUser",
                    "this user isn't logged in",
                ),
            },
            "GetUserByPID" => match here {
                Some(person) => Ok(vec![Value::Path(user_path(person.number))]),
                None => problem("org.freedesktop.login1.NoUserForPID", "nobody is logged in"),
            },
            "GetSeat" => match text {
                "" | "auto" | "self" | SEAT_ID => Ok(vec![Value::path(SEAT_PATH)]),
                _ => problem(
                    "org.freedesktop.login1.NoSuchSeat",
                    &format!("there is no seat {text}"),
                ),
            },
            "ListSessions" => {
                let sessions = here.map(|person| {
                    Value::Structure(vec![
                        Value::text(SESSION_ID),
                        Value::U32(person.number),
                        Value::text(&person.name),
                        Value::text(SEAT_ID),
                        Value::path(SESSION_PATH),
                    ])
                });
                Ok(vec![Value::List("(susso)", sessions.into_iter().collect())])
            }
            "ListUsers" => {
                let users = here.map(|person| {
                    Value::Structure(vec![
                        Value::U32(person.number),
                        Value::text(&person.name),
                        Value::Path(user_path(person.number)),
                    ])
                });
                Ok(vec![Value::List("(uso)", users.into_iter().collect())])
            }
            "ListSeats" => Ok(vec![Value::List(
                "(so)",
                vec![id_and_path(SEAT_ID, SEAT_PATH)],
            )]),
            "ListInhibitors" => Ok(vec![Value::List("(ssssuu)", Vec::new())]),
            "Inhibit" => unsupported(
                "nothing can hold up sleep or turning off, and this bus can't pass the file for it",
            ),
            "TerminateSession" => match here {
                Some(_) if is_session(text) => log_out(computer),
                _ => nobody(),
            },
            "TerminateUser" => match here {
                // As in logind, this number stands for the caller.
                Some(person) if word == person.number || word == u32::MAX => log_out(computer),
                _ => problem(
                    "org.freedesktop.login1.NoSuchUser",
                    "this user isn't logged in",
                ),
            },
            "TerminateSeat" => match (here, text) {
                (Some(_), "" | "auto" | "self" | SEAT_ID) => log_out(computer),
                _ => nobody(),
            },
            "CanPowerOff" => Ok(vec![Value::text(match computer.can_power_off() {
                true => "yes",
                false => "na",
            })]),
            "CanReboot" => Ok(vec![Value::text("yes")]),
            _ if member.starts_with("Can") => Ok(vec![Value::text("na")]),
            "PowerOff" => power_off(computer),
            "Reboot" => passed_on(computer.reboot(), "restart the computer"),
            "PowerOffWithFlags" | "RebootWithFlags" => match message.reader().u64() {
                Ok(0 | 1) if member == "PowerOffWithFlags" => power_off(computer),
                Ok(0 | 1) => passed_on(computer.reboot(), "restart the computer"),
                _ => unsupported("Minux knows none of these flags"),
            },
            // For restarting into something else. Asking for the usual one is fine.
            "SetRebootToFirmwareSetup" if word == 0 => Ok(Vec::new()),
            _ if interfaces::SLEEP.contains(&member) => problem(
                "org.freedesktop.login1.SleepVerbNotSupported",
                "Minux can't sleep yet",
            ),
            _ => unsupported(&format!("Minux has nothing for {member}")),
        }
    }

    /// What a seat, a session or a user can do.
    fn others(
        &mut self,
        object: Object,
        member: &str,
        message: &Message,
        here: Option<&Person>,
        computer: &mut impl Computer,
        signals: &mut Vec<Message>,
    ) -> Result<Vec<Value>> {
        let done = Ok(Vec::new());
        match (object, member) {
            (Object::Seat | Object::Session | Object::User, "Terminate") => match here {
                Some(_) => log_out(computer),
                None => problem(
                    "org.freedesktop.login1.NoSuchSession",
                    "nobody is logged in",
                ),
            },
            // It's the only one, so it's always in front.
            (Object::Session, "Activate") => done,
            (Object::Session, "Lock") if self.can_lock => {
                signals.push(signal(SESSION, "Lock"));
                done
            }
            (Object::Session, "Lock") => unsupported("this desktop has no lock screen"),
            // Only a password unlocks the screen, and only the lock screen checks that.
            (Object::Session, "Unlock") => problem(
                "org.freedesktop.DBus.Error.AccessDenied",
                "only the lock screen can do that",
            ),
            (Object::Session, "SetLockedHint") if self.can_lock => {
                let is_locked = message.reader().u32() == Ok(1);
                if is_locked != self.is_locked(here) {
                    self.locked = here.filter(|_| is_locked).map(|person| person.login);
                    signals.push(locked_changed(is_locked));
                }
                done
            }
            (Object::Session, "SetLockedHint") => unsupported("this desktop has no lock screen"),
            _ => unsupported(&format!("Minux has nothing for {member}")),
        }
    }

    fn is_locked(&self, here: Option<&Person>) -> bool {
        here.is_some_and(|person| self.locked == Some(person.login))
    }

    fn properties(
        &self,
        object: Object,
        member: &str,
        message: &Message,
        here: Option<&Person>,
    ) -> Result<Vec<Value>> {
        let interface = message.text(0).map_or("", |(text, _)| text);
        if object.interface() != Some(interface) && !interface.is_empty() {
            let why = format!("it has no {interface}");
            return Err(Problem("org.freedesktop.DBus.Error.UnknownInterface", why));
        }
        let all = self.values(object, here);
        let name = message.text(1).map_or("", |(text, _)| text);
        match member {
            "GetAll" => {
                let entries = all
                    .into_iter()
                    .map(|(name, value)| Value::entry(Value::text(name), value.variant()));
                Ok(vec![Value::List("{sv}", entries.collect())])
            }
            "Get" => match all.into_iter().find(|(other, _)| *other == name) {
                Some((_, value)) => Ok(vec![value.variant()]),
                None => problem(
                    "org.freedesktop.DBus.Error.UnknownProperty",
                    &format!("it has no property {name}"),
                ),
            },
            _ => problem(
                "org.freedesktop.DBus.Error.PropertyReadOnly",
                "nobody can set these",
            ),
        }
    }

    /// The properties of an object.
    fn values(&self, object: Object, here: Option<&Person>) -> Vec<(&'static str, Value)> {
        let no = || Value::Bool(false);
        let nothing = || Value::text("");
        let seat = || id_and_path(SEAT_ID, SEAT_PATH);
        let sessions = || {
            let session = here.map(|_| id_and_path(SESSION_ID, SESSION_PATH));
            Value::List("(so)", session.into_iter().collect())
        };
        // Without one, logind says it like this.
        let session = || match here {
            Some(_) => id_and_path(SESSION_ID, SESSION_PATH),
            None => id_and_path("", "/"),
        };
        let nobody = Person {
            name: String::new(),
            number: 0,
            login: 0,
        };
        let person = here.unwrap_or(&nobody);
        match object {
            Object::Directory => Vec::new(),
            Object::Manager => vec![
                ("RebootToFirmwareSetup", no()),
                ("RebootToBootLoaderMenu", Value::U64(u64::MAX)),
                ("RebootToBootLoaderEntry", nothing()),
                ("BootLoaderEntries", Value::List("s", Vec::new())),
                ("IdleHint", no()),
                ("BlockInhibited", nothing()),
                ("DelayInhibited", nothing()),
                ("PreparingForShutdown", no()),
                ("PreparingForSleep", no()),
                ("NCurrentSessions", Value::U64(here.is_some().into())),
            ],
            Object::Seat => vec![
                ("Id", Value::text(SEAT_ID)),
                ("ActiveSession", session()),
                ("CanTTY", no()),
                ("CanGraphical", Value::Bool(true)),
                ("Sessions", sessions()),
                ("IdleHint", no()),
            ],
            Object::Session => vec![
                ("Id", Value::text(SESSION_ID)),
                (
                    "User",
                    Value::Structure(vec![
                        Value::U32(person.number),
                        Value::Path(user_path(person.number)),
                    ]),
                ),
                ("Name", Value::text(&person.name)),
                ("VTNr", Value::U32(0)),
                ("Seat", seat()),
                ("TTY", nothing()),
                ("Display", nothing()),
                ("Remote", no()),
                ("RemoteHost", nothing()),
                ("Type", Value::text("wayland")),
                ("Class", Value::text("user")),
                ("Active", Value::Bool(true)),
                ("State", Value::text("active")),
                ("IdleHint", no()),
                ("CanIdle", no()),
                ("CanLock", Value::Bool(self.can_lock)),
                ("LockedHint", Value::Bool(self.is_locked(here))),
            ],
            Object::User => vec![
                ("UID", Value::U32(person.number)),
                ("GID", Value::U32(person.number)),
                ("Name", Value::text(&person.name)),
                ("Display", session()),
                ("State", Value::text("active")),
                ("Sessions", sessions()),
                ("IdleHint", no()),
                ("Linger", no()),
            ],
        }
    }
}

fn power_off(computer: &mut impl Computer) -> Result<Vec<Value>> {
    if !computer.can_power_off() {
        return unsupported("this computer doesn't say how to turn it off");
    }
    passed_on(computer.power_off(), "turn the computer off")
}

fn log_out(computer: &mut impl Computer) -> Result<Vec<Value>> {
    passed_on(computer.log_out(), "log out")
}

/// Which object has this path now.
fn find(path: &str, here: Option<&Person>) -> Option<Object> {
    if matches!(path, "/" | "/org" | "/org/freedesktop") {
        return Some(Object::Directory);
    }
    let rest = path.strip_prefix(ROOT)?;
    if rest.is_empty() {
        return Some(Object::Manager);
    }
    match rest.strip_prefix('/')?.split_once('/') {
        None => matches!(rest, "/session" | "/seat" | "/user").then_some(Object::Directory),
        Some(("seat", "auto" | "self" | SEAT_ID)) => Some(Object::Seat),
        Some(("session", "auto" | "self")) => here.map(|_| Object::Session),
        Some(("session", _)) if path == SESSION_PATH => here.map(|_| Object::Session),
        Some(("user", "self")) => here.map(|_| Object::User),
        Some(("user", _)) => here
            .filter(|person| path == user_path(person.number))
            .map(|_| Object::User),
        _ => None,
    }
}

fn signal(interface: &str, member: &str) -> Message {
    let mut signal = Message::new(Kind::Signal);
    signal.path = Some(SESSION_PATH.to_string());
    signal.interface = Some(interface.into());
    signal.member = Some(member.into());
    signal
}

fn locked_changed(is_locked: bool) -> Message {
    let hint = Value::entry(Value::text("LockedHint"), Value::Bool(is_locked).variant());
    signal(PROPERTIES, "PropertiesChanged")
        .with(&Value::text(SESSION))
        .with(&Value::List("{sv}", vec![hint]))
        .with(&Value::List("s", Vec::new()))
}
