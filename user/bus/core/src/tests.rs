extern crate std;

use super::*;
use std::println;

const LOGIN: &[u8] = b"\0AUTH EXTERNAL 30\r\nNEGOTIATE_UNIX_FD\r\nBEGIN\r\n";

fn read(bus: &mut Bus, number: Number) -> Vec<Message> {
    let mut bytes = std::vec![0; MOST_WAITING];
    let count = bus.read(number, &mut bytes);
    let mut rest = &bytes[..count];
    let mut messages = Vec::new();
    while !rest.is_empty() {
        let (one, others) = rest.split_at(length(rest).unwrap().unwrap());
        messages.push(Message::read(one).unwrap());
        rest = others;
    }
    messages
}

fn call(to: &str, member: &str) -> Message {
    let mut message = Message::new(Kind::Call);
    message.flags = 0;
    message.serial = 7;
    message.destination = Some(to.into());
    message.path = Some("/".into());
    message.member = Some(member.into());
    message
}

fn send(bus: &mut Bus, number: Number, message: &Message) {
    bus.write(number, &message.write()).unwrap();
}

/// Asks the bus, and returns the answer, which is the last message.
fn ask(bus: &mut Bus, number: Number, message: Message) -> Message {
    send(bus, number, &message);
    let answer = read(bus, number).pop().unwrap();
    assert_eq!(answer.reply_to, Some(7));
    assert_eq!(answer.sender.as_deref(), Some(BUS));
    answer
}

fn join(bus: &mut Bus, policy: &str) -> Number {
    let number = bus.connect(Policy::parse(policy).unwrap(), None);
    bus.write(number, LOGIN).unwrap();
    let mut answer = [0; 100];
    let count = bus.read(number, &mut answer);
    let answer = str::from_utf8(&answer[..count]).unwrap();
    assert!(answer.starts_with("OK ") && answer.ends_with("\r\nERROR\r\n"));
    let hello = ask(bus, number, call(BUS, "Hello"));
    assert_eq!(hello.text(0), Some((&*unique_of(number), false)));
    number
}

fn request(bus: &mut Bus, number: Number, name: &str, flags: u32) -> Option<u32> {
    let message = call(BUS, "RequestName").with_strings(&[name]);
    let answer = ask(bus, number, message.with_number(flags));
    (answer.kind == Kind::Return).then(|| answer.reader().u32().unwrap())
}

fn listen(bus: &mut Bus, number: Number, rule: &str) {
    let answer = ask(bus, number, call(BUS, "AddMatch").with_strings(&[rule]));
    assert_eq!(answer.kind, Kind::Return);
}

fn owner(bus: &mut Bus, number: Number, name: &str) -> Option<String> {
    let answer = ask(bus, number, call(BUS, "GetNameOwner").with_strings(&[name]));
    (answer.kind == Kind::Return).then(|| answer.text(0).unwrap().0.into())
}

fn changed() -> Message {
    let mut message = signal("Changed").with_strings(&["value"]);
    message.interface = Some("org.example.Clock".into());
    message.sender = None;
    message
}

#[test]
fn calls_and_answers_arrive() {
    let mut bus = Bus::new();
    let clock = join(&mut bus, "own org.example.Clock");
    let user = join(&mut bus, "talk org.example.Clock");
    assert_eq!(request(&mut bus, clock, "org.example.Clock", 0), Some(1));
    let mut message = call("org.example.Clock", "Time");
    message.sender = Some("org.example.Liar".into());
    send(&mut bus, user, &message);
    let got = read(&mut bus, clock).pop().unwrap();
    assert_eq!(got.sender, Some(unique_of(user)));
    assert_eq!(got.member.as_deref(), Some("Time"));

    let mut answer = done().with_strings(&["noon"]);
    answer.reply_to = Some(got.serial);
    answer.destination = got.sender;
    send(&mut bus, clock, &answer);
    let got = read(&mut bus, user).pop().unwrap();
    assert_eq!(got.text(0), Some(("noon", false)));
    // One call has one answer.
    send(&mut bus, clock, &answer);
    assert!(!bus.has_news(user));
}

#[test]
fn other_names_do_not_exist() {
    let mut bus = Bus::new();
    let clock = join(&mut bus, "own org.example.Clock");
    let other = join(&mut bus, "talk org.example.Other");
    request(&mut bus, clock, "org.example.Clock", 0);
    listen(&mut bus, other, "");
    listen(&mut bus, other, "eavesdrop='true',type='method_call'");
    for name in ["org.example.Clock", &unique_of(clock)] {
        assert_eq!(owner(&mut bus, other, name), None);
        let answer = ask(&mut bus, other, call(name, "Time"));
        let missing = "org.freedesktop.DBus.Error.ServiceUnknown";
        assert_eq!(answer.error.as_deref(), Some(missing));
    }
    let names = ask(&mut bus, other, call(BUS, "ListNames")).with_strings(&[""]);
    let bytes = String::from_utf8_lossy(&names.body).into_owned();
    assert!(bytes.contains(":1.2") && !bytes.contains("Clock") && !bytes.contains(":1.1"));
    assert_eq!(request(&mut bus, other, "org.example.Clock", 0), None);
    assert_eq!(request(&mut bus, other, "org.example.Other", 0), None);

    // It hears nothing of this one, not even that it's gone.
    assert!(!bus.has_news(clock));
    send(&mut bus, clock, &changed());
    bus.disconnect(clock);
    assert!(!bus.has_news(other));
}

#[test]
fn signals_need_a_rule_and_the_name() {
    let mut bus = Bus::new();
    let clock = join(&mut bus, "own org.example.Clock");
    let user = join(&mut bus, "talk org.example.*");
    request(&mut bus, clock, "org.example.Clock", 0);
    send(&mut bus, clock, &changed());
    assert!(!bus.has_news(user));
    listen(
        &mut bus,
        user,
        "type='signal',sender='org.example.Clock',arg0='value'",
    );
    listen(&mut bus, user, "member='Other'");
    send(&mut bus, clock, &changed());
    assert_eq!(read(&mut bus, user).len(), 1);
    let rule = "type='signal',sender='org.example.Clock',arg0='value'";
    ask(
        &mut bus,
        user,
        call(BUS, "RemoveMatch").with_strings(&[rule]),
    );
    send(&mut bus, clock, &changed());
    assert!(!bus.has_news(user));
}

#[test]
fn whoever_calls_can_be_called_back() {
    let mut bus = Bus::new();
    let watcher = join(&mut bus, "own org.example.Watcher");
    let item = join(&mut bus, "talk org.example.Watcher");
    request(&mut bus, watcher, "org.example.Watcher", 0);
    let name = unique_of(item);
    assert_eq!(owner(&mut bus, watcher, &name), None);
    send(&mut bus, item, &call("org.example.Watcher", "Register"));
    assert_eq!(owner(&mut bus, watcher, &name), Some(name.clone()));
    listen(&mut bus, watcher, "member='NameOwnerChanged',arg0=':1.2'");
    send(&mut bus, watcher, &call(&name, "Title"));
    assert_eq!(
        read(&mut bus, item).pop().unwrap().member.as_deref(),
        Some("Title")
    );
    // Its end is news, and answers the call.
    bus.disconnect(item);
    let news = read(&mut bus, watcher);
    assert_eq!(news[0].text(0), Some((&*name, false)));
    assert_eq!(news[0].text(2), Some(("", false)));
    assert_eq!(news[1].reply_to, Some(7));
    assert!(news[1].error.as_deref().unwrap().ends_with(".NoReply"));
}

#[test]
fn names_have_a_queue() {
    let mut bus = Bus::new();
    let [a, b, c] = [(); 3].map(|()| join(&mut bus, "own org.example.Name"));
    let name = "org.example.Name";
    assert_eq!(request(&mut bus, a, name, 0), Some(1));
    assert_eq!(request(&mut bus, a, name, 0), Some(4));
    assert_eq!(request(&mut bus, b, name, 4), Some(3));
    assert_eq!(request(&mut bus, b, name, 2 | 1), Some(2));
    listen(&mut bus, c, "member='NameOwnerChanged'");
    bus.disconnect(a);
    assert_eq!(owner(&mut bus, c, name), Some(unique_of(b)));
    // This one lets others replace it.
    assert_eq!(request(&mut bus, c, name, 2), Some(1));
    let lost = read(&mut bus, b);
    assert!(lost.iter().any(|m| m.member.as_deref() == Some("NameLost")));
    let answer = ask(&mut bus, c, call(BUS, "ReleaseName").with_strings(&[name]));
    assert_eq!(answer.reader().u32(), Ok(1));
    assert_eq!(owner(&mut bus, c, name), Some(unique_of(b)));
}

#[test]
fn hearing_is_not_talking() {
    let mut bus = Bus::new();
    let clock = join(&mut bus, "own org.example.Clock");
    let other = join(&mut bus, "own org.example.Other");
    let listener = join(&mut bus, "hear org.example.Clock");
    request(&mut bus, clock, "org.example.Clock", 0);
    request(&mut bus, other, "org.example.Other", 0);
    listen(&mut bus, listener, "");
    send(&mut bus, clock, &changed());
    assert_eq!(read(&mut bus, listener).len(), 1);
    send(&mut bus, other, &changed());
    assert!(!bus.has_news(listener));
    // It can't even find it.
    for name in ["org.example.Clock", &unique_of(clock)] {
        assert_eq!(owner(&mut bus, listener, name), None);
        assert!(ask(&mut bus, listener, call(name, "Time")).error.is_some());
    }
    assert!(!bus.has_news(clock));
}

#[test]
fn policies_only_shrink() {
    let policy = |text| Policy::parse(text).unwrap();
    let all = policy("own org.example.*\ntalk org.other.Name");
    for text in [
        "",
        "own org.example.A",
        "talk org.example.a.*",
        "talk org.other.Name",
        "hear org.other.Name",
        "hear org.example.*",
    ] {
        assert!(policy(text).is_within(&all), "{text}");
    }
    for text in [
        "own org.other.Name",
        "talk org.other.*",
        "talk org.examples",
        "hear org.other.*",
        "own org.exam.*",
    ] {
        assert!(!policy(text).is_within(&all), "{text}");
    }
    for text in [
        "own",
        "own x",
        "see org.example.A",
        "talk org.freedesktop.DBus",
        "talk :1.2",
    ] {
        assert_eq!(Policy::parse(text), None, "{text}");
    }
    assert_eq!(Policy::parse("own org.freedesktop.*"), None);
    assert_eq!(
        policy("own org.a.B, talk org.c.*"),
        policy("own org.a.B\ntalk org.c.*")
    );
    let tool = policy("talk *");
    assert!(policy("talk org.other.*").is_within(&tool) && !tool.is_within(&all));
    assert!(!policy("own org.other.Name").is_within(&tool) && !tool.may_own("org.a.B"));
    assert!(tool.is_within(&Policy::everything()) && !Policy::everything().is_within(&tool));
}

#[test]
fn bad_messages_end_the_connection() {
    let good = call("org.example.A", "B")
        .with_strings(&["text"])
        .with_list(&["a", "bc"]);
    let bytes = good.write();
    assert_eq!(Message::read(&bytes).as_ref(), Ok(&good));
    for length in 0..bytes.len() {
        assert!(Message::read(&bytes[..length]).is_err());
    }
    // Whatever changes, it stays a message that can be read again, or none at all.
    for at in 0..bytes.len() {
        for bit in 0..8 {
            let mut bytes = bytes.clone();
            bytes[at] ^= 1 << bit;
            if let Ok(message) = Message::read(&bytes) {
                assert_eq!(Message::read(&message.write()), Ok(message));
            }
        }
    }
    let mut bus = Bus::new();
    let early = bus.connect(Policy::default(), None);
    assert_eq!(bus.write(early, b"AUTH"), Err(Misbehaved));
    let early = bus.connect(Policy::default(), None);
    let bytes = [LOGIN, &call("org.example.A", "B").write()].concat();
    assert_eq!(bus.write(early, &bytes), Err(Misbehaved));
    println!("checked {} bytes", bytes.len());
}

#[test]
fn deep_values_have_a_limit() {
    let mut message = call("org.example.A", "B");
    message.signature = "v".into();
    // Variants in variants.
    message.body = [1, b'v', 0].repeat(100);
    message.body.extend([1, b'y', 0, 5]);
    assert_eq!(Message::read(&message.write()), Err(Invalid));
    message.body = [1, b'v', 0].repeat(10);
    message.body.extend([1, b'y', 0, 5]);
    assert!(Message::read(&message.write()).is_ok());
}

#[test]
fn full_queues_do_not_grow() {
    let mut bus = Bus::new();
    let slow = join(&mut bus, "own org.example.Slow");
    let fast = join(&mut bus, "talk org.example.Slow");
    request(&mut bus, slow, "org.example.Slow", 0);
    let text = "x".repeat(MAX_MESSAGE / 2);
    let message = call("org.example.Slow", "Take").with_strings(&[&text]);
    for _ in 0..3 {
        send(&mut bus, fast, &message);
        assert!(!bus.has_news(fast));
    }
    let answer = ask(&mut bus, fast, message);
    assert!(answer.error.unwrap().ends_with(".LimitsExceeded"));
}

#[test]
fn writes_values() {
    use value::Value;
    let entry = Value::entry(Value::text("Locked"), Value::Bool(true).variant());
    let pair = Value::Structure(std::vec![Value::U32(1000), Value::path("/user/_1000")]);
    let message = Message::new(Kind::Return)
        .with(&Value::U64(1 << 40))
        .with(&Value::List("{sv}", std::vec![entry.clone(), entry]))
        .with(&pair.variant())
        // The padding is there even if nothing follows.
        .with(&Value::List("(so)", Vec::new()))
        .with(&Value::text("end"));
    assert_eq!(message.signature, "ta{sv}va(so)s");
    // Reading checks everything against the signature.
    let mut again = message;
    again.reply_to = Some(1);
    let read = Message::read(&again.write()).unwrap();
    assert_eq!(read.reader().u64(), Ok(1 << 40));
    assert_eq!(read.body, again.body);
}

#[test]
fn others_learn_who_the_picker_knows() {
    let mut bus = Bus::new();
    let portal = join(&mut bus, "own org.example.Portal");
    request(&mut bus, portal, "org.example.Portal", 0);
    let policy = Policy::parse("talk org.example.Portal").unwrap();
    let user = bus.connect(policy, Some(3));
    bus.write(user, LOGIN).unwrap();
    bus.read(user, &mut [0; 100]);
    ask(&mut bus, user, call(BUS, "Hello"));
    let credentials = |bus: &mut Bus, from, of| {
        let question = call(BUS, "GetConnectionCredentials").with_strings(&[&unique_of(of)]);
        let answer = ask(bus, from, question);
        let mut found = Vec::new();
        let read = answer.reader().dictionary(|key, kind, mut value| {
            found.push((String::from(key), String::from(kind), value.u64().unwrap()));
        });
        (answer.kind == Kind::Return).then(|| read.map(|()| found).unwrap())
    };
    // Nobody finds a program that didn't contact them.
    assert_eq!(credentials(&mut bus, portal, user), None);
    send(&mut bus, user, &call("org.example.Portal", "Open"));
    read(&mut bus, portal);
    let expected = (PICKER.into(), "t".into(), 3);
    assert_eq!(credentials(&mut bus, portal, user), Some([expected].into()));
    assert_eq!(credentials(&mut bus, user, portal), Some(Vec::new()));
}

#[test]
fn programs_find_what_they_can_call() {
    let mut bus = Bus::new();
    let portal = join(&mut bus, "own org.example.Portal");
    let user = join(
        &mut bus,
        "talk org.example.Portal, talk org.example.Missing",
    );
    let other = join(&mut bus, "talk org.example.Other");
    request(&mut bus, portal, "org.example.Portal", 0);
    for (number, expected) in [(user, &[BUS, "org.example.Portal"][..]), (other, &[BUS])] {
        let answer = ask(&mut bus, number, call(BUS, "ListActivatableNames"));
        assert_eq!(answer.body, done().with_list(expected).body);
    }
}
