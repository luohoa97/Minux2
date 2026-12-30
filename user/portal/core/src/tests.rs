use super::*;
use alloc::vec;

/// What a program's call looks like once the bus passed it on.
fn call(interface: &str, member: &str) -> Message {
    let mut call = call_bus(member);
    call.serial = 5;
    call.sender = Some(":1.42".into());
    call.destination = Some(NAME.into());
    call.path = Some(PATH.into());
    call.interface = Some(interface.into());
    call
}

/// Goes through the bytes, which checks the message.
fn sent(message: &Message) -> Message {
    Message::read(&message.write()).unwrap()
}

/// `a{sv}` with values that [`Value`] doesn't have. Each is a key, a type and the bytes.
fn options(mut message: Message, all: &[(&str, &str, &[u8])]) -> Message {
    message = message.with_strings(&["wayland:1", "Open"]);
    let align = |body: &mut Vec<u8>, to| body.resize(body.len().next_multiple_of(to), 0);
    align(&mut message.body, 4);
    let place = message.body.len();
    message.body.extend([0; 4]);
    align(&mut message.body, 8);
    let start = message.body.len();
    for (key, kind, value) in all {
        align(&mut message.body, 8);
        message.body.extend((key.len() as u32).to_le_bytes());
        message.body.extend(key.bytes());
        message.body.extend([0, kind.len() as u8]);
        message.body.extend(kind.bytes());
        message.body.push(0);
        align(&mut message.body, 4);
        message.body.extend(*value);
    }
    let length = (message.body.len() - start) as u32;
    message.body[place..place + 4].copy_from_slice(&length.to_le_bytes());
    message.signature.push_str("a{sv}");
    sent(&message)
}

#[test]
fn a_program_asks_to_open_a_file() {
    let message = options(
        call(FILE_CHOOSER, "OpenFile"),
        &[
            ("handle_token", "s", b"\x05\0\0\0gtk12\0"),
            ("multiple", "b", b"\x01\0\0\0"),
            ("directory", "b", b"\0\0\0\0"),
        ],
    );
    let handle = "/org/freedesktop/portal/desktop/request/1_42/gtk12";
    let expected = Incoming::Ask {
        handle: handle.into(),
        what: What::Open,
    };
    assert_eq!(read(&message), expected);
    let answer = sent(&accepted(&message, handle));
    assert_eq!(answer.text(0), Some((handle, true)));
    assert_eq!(answer.reply_to, Some(5));
    assert_eq!(answer.destination.as_deref(), Some(":1.42"));
}

#[test]
fn a_program_suggests_a_name() {
    let name: (_, _, &[u8]) = ("current_name", "s", b"\x05\0\0\0a.txt\0");
    let file: (_, _, &[u8]) = ("current_file", "ay", b"\x0c\0\0\0/picked/3/b\0");
    for (options_, expected) in [
        (&[file, name][..], &b"a.txt"[..]),
        (&[file], b"/picked/3/b"),
        (&[], b""),
    ] {
        let message = options(call(FILE_CHOOSER, "SaveFile"), options_);
        let Incoming::Ask { what, .. } = read(&message) else {
            panic!("it asks for a file");
        };
        assert_eq!(what, What::Save(expected.into()));
    }
}

#[test]
fn directories_are_something_else() {
    let directory: (_, _, &[u8]) = ("directory", "b", b"\x01\0\0\0");
    for (member, options_) in [("OpenFile", &[directory][..]), ("SaveFiles", &[])] {
        let Incoming::Ask { what, .. } = read(&options(call(FILE_CHOOSER, member), options_))
        else {
            panic!("it asks for something");
        };
        assert_eq!(what, What::Unknown);
    }
}

#[test]
fn tokens_stay_in_their_place() {
    let start = "/org/freedesktop/portal/desktop/request/1_7/";
    for (token, expected) in [
        ("a_1", "a_1"),
        ("../../x", "x"),
        ("", "minux"),
        ("/", "minux"),
    ] {
        assert_eq!(handle(":1.7", token), [start, expected].concat());
    }
    assert_eq!(handle(":1.7", &"a".repeat(1000)).len(), start.len() + 64);
}

#[test]
fn it_says_its_version() {
    let get = call(PROPERTIES, "Get").with_strings(&[FILE_CHOOSER, "version"]);
    let Incoming::Answer(answer) = read(&sent(&get)) else {
        panic!("it needs an answer");
    };
    let answer = sent(&answer);
    assert_eq!((answer.kind, &*answer.signature), (Kind::Return, "v"));
    assert_eq!(answer.body, [1, b'u', 0, 0, 3, 0, 0, 0]);
    let other = call(PROPERTIES, "Get").with_strings(&["org.freedesktop.portal.Camera", "version"]);
    assert!(matches!(read(&other), Incoming::Answer(answer) if answer.kind == Kind::Error));
    let other = call("org.freedesktop.portal.Camera", "AccessCamera");
    assert!(matches!(read(&other), Incoming::Answer(answer) if answer.kind == Kind::Error));
}

#[test]
fn a_program_closes_its_request() {
    let mut close = call(REQUEST, "Close");
    let path = handle(":1.42", "a");
    close.path = Some(path.clone());
    assert_eq!(read(&sent(&close)), Incoming::Close { handle: path });
}

#[test]
fn responses_have_the_file() {
    let path = "/picked/3/50% für mich.txt";
    let handle = handle(":1.42", "a");
    let picked = sent(&response(":1.42", &handle, Outcome::Picked(path)));
    assert_eq!(picked.signature, "ua{sv}");
    let body = String::from_utf8_lossy(&picked.body);
    assert!(body.contains("file:///picked/3/50%25%20f%C3%BCr%20mich.txt\0"));
    for (outcome, code) in [(Outcome::Cancelled, 1), (Outcome::Failed, 2)] {
        let signal = sent(&response(":1.42", &handle, outcome));
        let mut reader = signal.reader();
        assert_eq!(reader.u32(), Ok(code));
        let mut found = vec![];
        let read = reader.dictionary(|key, kind, mut value| {
            found.push((String::from(key), String::from(kind), value.u32()));
        });
        assert_eq!(read, Ok(()));
        assert_eq!(found, [("uris".into(), "as".into(), Ok(0))]);
    }
}

#[test]
fn only_the_bus_says_who_a_program_is() {
    let mut answer = Message::new(Kind::Return);
    answer.reply_to = Some(1);
    answer.sender = Some(BUS.into());
    let known = answer
        .clone()
        .with_dictionary(&[(PICKER, Value::Long(1 << 40))]);
    assert_eq!(number_in(&sent(&known)), Some(1 << 40));
    assert_eq!(number_in(&sent(&answer.with_dictionary(&[]))), None);
    let mut lie = known;
    lie.sender = Some(":1.42".into());
    assert_eq!(number_in(&sent(&lie)), None);
}
