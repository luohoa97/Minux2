extern crate std;

use super::*;
use bus_core::{BUS, wire::length};
use std::println;

/// Writes down what it's asked to do.
#[derive(Default)]
struct Fake {
    here: Option<Person>,
    is_old: bool,
    is_broken: bool,
    did: Vec<&'static str>,
}

impl Fake {
    fn doing(&mut self, what: &'static str) -> core::result::Result<(), Refused> {
        self.did.push(what);
        if self.is_broken { Err(Refused) } else { Ok(()) }
    }
}

impl Computer for Fake {
    fn here(&mut self) -> Option<Person> {
        self.here.clone()
    }
    fn can_power_off(&mut self) -> bool {
        !self.is_old
    }
    fn power_off(&mut self) -> core::result::Result<(), Refused> {
        self.doing("power off")
    }
    fn reboot(&mut self) -> core::result::Result<(), Refused> {
        self.doing("reboot")
    }
    fn log_out(&mut self) -> core::result::Result<(), Refused> {
        self.doing("log out")
    }
}

fn bob() -> Fake {
    let here = Some(Person {
        name: "bob".into(),
        number: 1001,
        login: 3,
    });
    Fake {
        here,
        ..Fake::default()
    }
}

fn call(path: &str, interface: &str, member: &str) -> Message {
    let mut message = Message::new(Kind::Call);
    message.flags = 0;
    message.serial = 7;
    message.sender = Some(":1.5".into());
    message.path = Some(path.into());
    message.interface = Some(interface.into());
    message.member = Some(member.into());
    message
}

/// Asks, and returns the answer and the signals, as they arrive.
fn ask(service: &mut Service, fake: &mut Fake, message: &Message) -> (Message, Vec<Message>) {
    let mut all = service
        .handle(message, fake)
        .into_iter()
        .map(|mut message| {
            message.serial = 1;
            Message::read(&message.write()).unwrap()
        });
    let answer = all.next().unwrap();
    assert_eq!(answer.reply_to, Some(7));
    assert_eq!(answer.destination.as_deref(), Some(":1.5"));
    (answer, all.collect())
}

fn manager(fake: &mut Fake, member: &str, value: Option<Value>) -> Message {
    let mut message = call(ROOT, MANAGER, member);
    if let Some(value) = value {
        message = message.with(&value);
    }
    ask(&mut Service::new(true), fake, &message).0
}

fn text(message: &Message) -> &str {
    assert_eq!(message.kind, Kind::Return, "{message:?}");
    message.reader().string().unwrap()
}

fn error(message: &Message) -> &str {
    assert_eq!(message.kind, Kind::Error, "{message:?}");
    let name = message.error.as_deref().unwrap();
    name.rsplit('.').next().unwrap()
}

#[test]
fn passes_on() {
    let yes = || Some(Value::Bool(true));
    let mut fake = bob();
    for (member, value) in [
        ("PowerOff", yes()),
        ("PowerOffWithFlags", Some(Value::U64(0))),
        ("Reboot", yes()),
        ("RebootWithFlags", Some(Value::U64(1))),
        ("TerminateSession", Some(Value::text(""))),
        ("TerminateSession", Some(Value::text("1"))),
        ("TerminateUser", Some(Value::U32(1001))),
        ("TerminateSeat", Some(Value::text("seat0"))),
    ] {
        let answer = manager(&mut fake, member, value);
        assert_eq!((answer.kind, &*answer.signature), (Kind::Return, ""));
    }
    let terminate = call(SESSION_PATH, SESSION, "Terminate");
    ask(&mut Service::new(false), &mut fake, &terminate);
    let expected = ["power off", "reboot", "log out"];
    let times = [2, 2, 5];
    let expected = expected.iter().zip(times);
    let expected: Vec<_> = expected.flat_map(|(what, n)| vec![*what; n]).collect();
    assert_eq!(fake.did, expected);

    fake.is_broken = true;
    assert_eq!(error(&manager(&mut fake, "Reboot", yes())), "Failed");
}

#[test]
fn does_nothing_else() {
    let mut fake = bob();
    let others = [
        ("TerminateSession", Value::text("2")),
        ("TerminateUser", Value::U32(1000)),
        ("RebootWithFlags", Value::U64(2)),
        ("PowerOff", Value::text("")),
        ("Halt", Value::Bool(false)),
        ("SetRebootToFirmwareSetup", Value::Bool(true)),
    ];
    for (member, value) in others {
        error(&manager(&mut fake, member, Some(value)));
    }
    let wrong = [("Reboot", SESSION), ("Terminate", MANAGER)];
    for (member, interface) in wrong {
        let message = call(ROOT, interface, member);
        let (answer, _) = ask(&mut Service::new(true), &mut fake, &message);
        assert_eq!(error(&answer), "UnknownMethod");
    }
    // Before the login, nobody can be logged out.
    fake.here = None;
    let end = manager(&mut fake, "TerminateSession", Some(Value::text("")));
    assert_eq!(error(&end), "NoSuchSession");
    assert!(fake.did.is_empty());
    // COSMIC asks for the usual restart like this first.
    let usual = Some(Value::Bool(false));
    let answer = manager(&mut fake, "SetRebootToFirmwareSetup", usual);
    assert_eq!(answer.kind, Kind::Return);
}

#[test]
fn says_what_is_missing() {
    let mut fake = bob();
    assert_eq!(text(&manager(&mut fake, "CanPowerOff", None)), "yes");
    assert_eq!(text(&manager(&mut fake, "CanReboot", None)), "yes");
    for verb in interfaces::SLEEP {
        let can = manager(&mut fake, &format!("Can{verb}"), None);
        assert_eq!(text(&can), "na");
        let value = match *verb {
            "Sleep" => Value::U64(0),
            _ => Value::Bool(true),
        };
        let answer = manager(&mut fake, verb, Some(value));
        assert_eq!(error(&answer), "SleepVerbNotSupported");
    }
    assert_eq!(text(&manager(&mut fake, "CanHalt", None)), "na");
    fake.is_old = true;
    assert_eq!(text(&manager(&mut fake, "CanPowerOff", None)), "na");
    let answer = manager(&mut fake, "PowerOff", Some(Value::Bool(true)));
    assert_eq!(error(&answer), "NotSupported");
    assert!(fake.did.is_empty());
}

#[test]
fn finds_the_session() {
    let mut fake = bob();
    for id in ["", "auto", "self", "1"] {
        let answer = manager(&mut fake, "GetSession", Some(Value::text(id)));
        assert_eq!(text(&answer), SESSION_PATH);
    }
    let by_number = manager(&mut fake, "GetSessionByPID", Some(Value::U32(0)));
    assert_eq!(text(&by_number), SESSION_PATH);
    let user = manager(&mut fake, "GetUser", Some(Value::U32(1001)));
    assert_eq!(text(&user), "/org/freedesktop/login1/user/_1001");
    let list = manager(&mut fake, "ListSessions", None);
    assert_eq!(list.signature, "a(susso)");
    assert!(list.body.windows(4).any(|part| part == b"bob\0"));

    fake.here = None;
    let answer = manager(&mut fake, "GetSession", Some(Value::text("")));
    assert_eq!(error(&answer), "NoSuchSession");
    assert_eq!(manager(&mut fake, "ListSessions", None).body[..4], [0; 4]);
    let gone = call(SESSION_PATH, PEER, "Ping");
    let (answer, _) = ask(&mut Service::new(true), &mut fake, &gone);
    assert_eq!(error(&answer), "UnknownObject");
}

fn locked_hint(service: &mut Service, fake: &mut Fake) -> bool {
    let get = call(SESSION_PATH, PROPERTIES, "Get").with_strings(&[SESSION, "LockedHint"]);
    let (answer, _) = ask(service, fake, &get);
    assert_eq!(answer.signature, "v");
    // One byte for the length, the type and its end, and one to align.
    answer.body[4] == 1
}

#[test]
fn locks() {
    let mut fake = bob();
    let mut service = Service::new(true);
    let lock = call(SESSION_PATH, SESSION, "Lock");
    let (answer, signals) = ask(&mut service, &mut fake, &lock);
    assert_eq!(answer.kind, Kind::Return);
    assert_eq!(signals.len(), 1);
    assert_eq!(signals[0].kind, Kind::Signal);
    assert_eq!(signals[0].member.as_deref(), Some("Lock"));
    assert_eq!(signals[0].path.as_deref(), Some(SESSION_PATH));

    // The lock screen says when it's there.
    assert!(!locked_hint(&mut service, &mut fake));
    let hint = call(SESSION_PATH, SESSION, "SetLockedHint").with(&Value::Bool(true));
    let (_, signals) = ask(&mut service, &mut fake, &hint);
    assert_eq!(signals[0].member.as_deref(), Some("PropertiesChanged"));
    assert!(locked_hint(&mut service, &mut fake));
    assert!(ask(&mut service, &mut fake, &hint).1.is_empty());

    // Nobody gets around the password.
    let unlock = call(SESSION_PATH, SESSION, "Unlock");
    let (answer, signals) = ask(&mut service, &mut fake, &unlock);
    assert_eq!(error(&answer), "AccessDenied");
    assert!(signals.is_empty() && locked_hint(&mut service, &mut fake));

    // The next login starts with an open one.
    fake.here.as_mut().unwrap().login += 1;
    assert!(!locked_hint(&mut service, &mut fake));

    // Without a lock screen, nobody may believe that it's locked.
    let (answer, signals) = ask(&mut Service::new(false), &mut fake, &lock);
    assert_eq!(error(&answer), "NotSupported");
    assert!(signals.is_empty());
}

#[test]
fn properties_and_descriptions_agree() {
    let mut fake = bob();
    let user = user_path(1001);
    for (path, interface) in [
        (ROOT, MANAGER),
        (SEAT_PATH, SEAT),
        (SESSION_PATH, SESSION),
        (&*user, USER),
    ] {
        let mut service = Service::new(true);
        let all = call(path, PROPERTIES, "GetAll").with_strings(&[interface]);
        assert_eq!(ask(&mut service, &mut fake, &all).0.signature, "a{sv}");
        let introspect = call(path, INTROSPECTABLE, "Introspect");
        let (answer, _) = ask(&mut service, &mut fake, &introspect);
        let xml = text(&answer);
        println!("{xml}");
        assert!(xml.contains(&format!("<interface name=\"{interface}\">")));
        for part in xml.split("<property name=\"").skip(1) {
            let name = part.split('"').next().unwrap();
            let get = call(path, PROPERTIES, "Get").with_strings(&[interface, name]);
            assert_eq!(ask(&mut service, &mut fake, &get).0.signature, "v");
        }
        let get = call(path, PROPERTIES, "Get").with_strings(&[interface, "Nothing"]);
        let (answer, _) = ask(&mut service, &mut fake, &get);
        assert_eq!(error(&answer), "UnknownProperty");
    }
    // Whoever walks through all objects finds each one.
    let mut paths = vec![String::from("/")];
    let mut count = 0;
    while let Some(path) = paths.pop() {
        count += 1;
        let introspect = call(&path, INTROSPECTABLE, "Introspect");
        let (answer, _) = ask(&mut Service::new(true), &mut fake, &introspect);
        let nodes = text(&answer).split("<node name=\"").skip(1);
        paths.extend(nodes.map(|node| {
            let name = node.split('"').next().unwrap();
            format!("{}/{name}", path.trim_end_matches('/'))
        }));
    }
    assert_eq!(count, 10);
}

/// The same bytes as from the bus, in small pieces.
#[test]
fn connects() {
    let mut link = Link::default();
    let start = link.start();
    let login = b"\0AUTH EXTERNAL 30\r\nBEGIN\r\n";
    let calls = start.strip_prefix(login).unwrap();
    let (hello, name) = calls.split_at(length(calls).unwrap().unwrap());
    let member = |bytes| Message::read(bytes).unwrap().member.unwrap();
    assert_eq!(member(hello), "Hello");
    assert_eq!(member(name), "RequestName");

    let mut owned = Message::new(Kind::Return).with_number(1);
    owned.sender = Some(BUS.into());
    owned.reply_to = Some(REQUEST_SERIAL);
    owned.serial = 1;
    let mut bytes = b"OK 1234\r\n".to_vec();
    bytes.extend(owned.write());
    bytes.extend(call(ROOT, MANAGER, "CanReboot").write());
    let mut messages = Vec::new();
    for byte in bytes {
        messages.extend(link.take(&[byte]).unwrap());
    }
    assert!(link.is_named);
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].member.as_deref(), Some("CanReboot"));

    assert!(Link::default().take(b"REJECTED\r\n").is_err());
    let mut refused = Link::default();
    owned.body = 3_u32.to_le_bytes().to_vec();
    refused.take(b"OK 1\r\n").unwrap();
    assert!(refused.take(&owned.write()).is_err());
}

const REQUEST_SERIAL: u32 = 2;
