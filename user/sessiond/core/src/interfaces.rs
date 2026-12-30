//! Which methods there are, with their types. Those of logind that nothing on a desktop calls
//! are missing, so whoever tries one gets the usual error for that.

use crate::{Object, Person, ROOT, SEAT_ID, Service};
use alloc::{format, string::String};
use core::fmt::Write;

pub const MANAGER: &str = "org.freedesktop.login1.Manager";
pub const SEAT: &str = "org.freedesktop.login1.Seat";
pub const SESSION: &str = "org.freedesktop.login1.Session";
pub const USER: &str = "org.freedesktop.login1.User";
pub const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
pub const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
pub const PEER: &str = "org.freedesktop.DBus.Peer";

/// All ways to sleep. For each, there is one with `Can` before it.
pub const SLEEP: &[&str] = &[
    "Suspend",
    "Hibernate",
    "HybridSleep",
    "SuspendThenHibernate",
    "Sleep",
];

pub struct Method {
    name: &'static str,
    /// The types of the arguments.
    pub takes: &'static str,
    /// Those of the answer.
    returns: &'static str,
}

const fn method(name: &'static str, takes: &'static str, returns: &'static str) -> Method {
    Method {
        name,
        takes,
        returns,
    }
}

const MANAGER_METHODS: &[Method] = &[
    method("GetSession", "s", "o"),
    method("GetSessionByPID", "u", "o"),
    method("GetUser", "u", "o"),
    method("GetUserByPID", "u", "o"),
    method("GetSeat", "s", "o"),
    method("ListSessions", "", "a(susso)"),
    method("ListUsers", "", "a(uso)"),
    method("ListSeats", "", "a(so)"),
    method("ListInhibitors", "", "a(ssssuu)"),
    // The answer would be a file descriptor.
    method("Inhibit", "ssss", "h"),
    method("TerminateSession", "s", ""),
    method("TerminateUser", "u", ""),
    method("TerminateSeat", "s", ""),
    method("CanPowerOff", "", "s"),
    method("CanReboot", "", "s"),
    method("CanHalt", "", "s"),
    method("CanSuspend", "", "s"),
    method("CanHibernate", "", "s"),
    method("CanHybridSleep", "", "s"),
    method("CanSuspendThenHibernate", "", "s"),
    method("CanSleep", "", "s"),
    method("CanRebootToFirmwareSetup", "", "s"),
    method("CanRebootToBootLoaderMenu", "", "s"),
    method("CanRebootToBootLoaderEntry", "", "s"),
    method("PowerOff", "b", ""),
    method("PowerOffWithFlags", "t", ""),
    method("Reboot", "b", ""),
    method("RebootWithFlags", "t", ""),
    method("Halt", "b", ""),
    method("Suspend", "b", ""),
    method("Hibernate", "b", ""),
    method("HybridSleep", "b", ""),
    method("SuspendThenHibernate", "b", ""),
    method("Sleep", "t", ""),
    method("SetRebootToFirmwareSetup", "b", ""),
    method("SetRebootToBootLoaderMenu", "t", ""),
    method("SetRebootToBootLoaderEntry", "s", ""),
];

const SEAT_METHODS: &[Method] = &[
    method("Terminate", "", ""),
    method("SwitchTo", "u", ""),
    method("SwitchToNext", "", ""),
    method("SwitchToPrevious", "", ""),
];

const SESSION_METHODS: &[Method] = &[
    method("Terminate", "", ""),
    method("Activate", "", ""),
    method("Lock", "", ""),
    method("Unlock", "", ""),
    method("SetLockedHint", "b", ""),
    method("SetIdleHint", "b", ""),
    method("SetBrightness", "ssu", ""),
    // Init hands a compositor its screen and its keys, so it has nothing to take here.
    method("TakeControl", "b", ""),
    method("ReleaseControl", "", ""),
    method("TakeDevice", "uu", "hb"),
    method("ReleaseDevice", "uu", ""),
];

const USER_METHODS: &[Method] = &[method("Terminate", "", "")];

const PROPERTY_METHODS: &[Method] = &[
    method("Get", "ss", "v"),
    method("GetAll", "s", "a{sv}"),
    method("Set", "ssv", ""),
];

const DESCRIBING: &[Method] = &[method("Introspect", "", "s")];

const PEER_METHODS: &[Method] = &[method("Ping", "", ""), method("GetMachineId", "", "s")];

fn methods(interface: &str) -> &'static [Method] {
    match interface {
        MANAGER => MANAGER_METHODS,
        SEAT => SEAT_METHODS,
        SESSION => SESSION_METHODS,
        USER => USER_METHODS,
        PROPERTIES => PROPERTY_METHODS,
        INTROSPECTABLE => DESCRIBING,
        PEER => PEER_METHODS,
        _ => &[],
    }
}

/// The names of the signals, and the types of what they say.
fn signals(interface: &str) -> &'static [(&'static str, &'static str)] {
    match interface {
        // Neither ever comes: Minux can't sleep, and it doesn't wait for programs when it
        // turns off. But desktops want to listen.
        MANAGER => &[("PrepareForSleep", "b"), ("PrepareForShutdown", "b")],
        SESSION => &[("Lock", ""), ("Unlock", "")],
        PROPERTIES => &[("PropertiesChanged", "sa{sv}as")],
        _ => &[],
    }
}

pub fn method_of(interface: &str, name: &str) -> Option<&'static Method> {
    methods(interface).iter().find(|method| method.name == name)
}

/// Splits a signature into single types. None of ours has a mistake.
fn types(mut signature: &str) -> impl Iterator<Item = &str> {
    core::iter::from_fn(move || {
        let start = signature.trim_start_matches('a').as_bytes().first()?;
        let arrays = signature.len() - signature.trim_start_matches('a').len();
        let length = match start {
            // There are none inside of each other.
            b'(' | b'{' => signature.find([')', '}'])? + 1,
            _ => arrays + 1,
        };
        let (one, rest) = signature.split_at(length);
        signature = rest;
        Some(one)
    })
}

/// The XML that says what an object has. Qt reads it before it calls anything.
pub fn describe(path: &str, object: Object, here: Option<&Person>) -> String {
    let mut text = String::from(
        "<!DOCTYPE node PUBLIC \"-//freedesktop//DTD D-BUS Object Introspection 1.0//EN\"\n\
         \"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd\">\n<node>\n",
    );
    let properties = (object != Object::Directory).then_some(PROPERTIES);
    let all = [
        object.interface(),
        properties,
        Some(INTROSPECTABLE),
        Some(PEER),
    ];
    for interface in all.into_iter().flatten() {
        // Writing to a string can't fail.
        let _ = add(&mut text, interface, object, here);
    }
    let user = here.map(|person| format!("_{}", person.number));
    let children = match path {
        "/" => Some("org"),
        "/org" => Some("freedesktop"),
        "/org/freedesktop" => Some("login1"),
        ROOT => Some("session seat user"),
        _ if object != Object::Directory => None,
        _ if path.ends_with("/seat") => Some(SEAT_ID),
        _ if path.ends_with("/session") => here.map(|_| "_31"),
        _ => user.as_deref(),
    };
    for child in children.into_iter().flat_map(str::split_whitespace) {
        let _ = writeln!(text, " <node name=\"{child}\"/>");
    }
    text.push_str("</node>\n");
    text
}

fn add(
    text: &mut String,
    interface: &str,
    object: Object,
    here: Option<&Person>,
) -> core::fmt::Result {
    writeln!(text, " <interface name=\"{interface}\">")?;
    for method in methods(interface) {
        writeln!(text, "  <method name=\"{}\">", method.name)?;
        for (direction, all) in [("in", method.takes), ("out", method.returns)] {
            for kind in types(all) {
                writeln!(text, "   <arg type=\"{kind}\" direction=\"{direction}\"/>")?;
            }
        }
        writeln!(text, "  </method>")?;
    }
    for (name, all) in signals(interface) {
        writeln!(text, "  <signal name=\"{name}\">")?;
        for kind in types(all) {
            writeln!(text, "   <arg type=\"{kind}\"/>")?;
        }
        writeln!(text, "  </signal>")?;
    }
    if object.interface() == Some(interface) {
        for (name, value) in Service::default().values(object, here) {
            let kind = value.signature();
            writeln!(
                text,
                "  <property name=\"{name}\" type=\"{kind}\" access=\"read\"/>"
            )?;
        }
    }
    writeln!(text, " </interface>")
}
