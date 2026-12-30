use crate::{ADD, Action, Name, ProgramName, REMOVE, Recovery, flags};

#[test]
fn recovery_keys_can_be_typed() {
    let key = Recovery(core::array::from_fn(|i| i as u8 * 17));
    let text = key.text();
    assert_eq!(&text, b"0011-2233-4455-6677-8899-aabb-ccdd-eeff");
    let is_right = |text: &[u8]| Recovery::read(text).is_some_and(|read| read.0 == key.0);
    assert!(is_right(&text));
    assert!(is_right(b"00112233445566778899AABBCCDDEEFF"));
    assert!(is_right(b"0011 2233 4455 6677 8899 aabb ccdd eeff "));
    assert!(!is_right(b"1011-2233-4455-6677-8899-aabb-ccdd-eeff"));
    for wrong in [
        &b""[..],
        b"correct horse",
        &text[..38],
        b"0011-2233-4455-6677-8899-aabb-ccdd-eeff-0",
    ] {
        assert!(Recovery::read(wrong).is_none());
    }
}

#[test]
fn recovery_keys_fit_in_a_message() {
    let key = Recovery(core::array::from_fn(|i| i as u8));
    assert!(Recovery::from_words(key.words()).is_some_and(|read| read.0 == key.0));
    assert!(Recovery::from_words([0; 4]).is_none());
}

#[test]
fn actions_fit_in_a_message() {
    let program = |name, installs| Action::Program {
        name: ProgramName::new(name).unwrap(),
        installs,
    };
    let user = |what, flags| Action::User {
        name: Name::new("bob"),
        what,
        flags,
    };
    let long = "abcdefghijklmnopqrstuvwxyz-0123.";
    let all = [
        program("a", true),
        program("a", false),
        program(long, true),
        program(long, false),
        user(ADD, flags::MANAGES),
        user(REMOVE, 0),
    ];
    for (i, action) in all.iter().enumerate() {
        assert_eq!(Action::from_words(action.words()), Some(*action));
        assert!(action.is_dangerous());
        assert!(all[..i].iter().all(|other| other.words() != action.words()));
    }
    for name in ["", "-a", "A", "a b", "a\0b", &[long, "x"].concat()] {
        assert_eq!(ProgramName::new(name), None, "{name:?}");
    }
    assert_eq!(Action::from_words([0, 0, 0, 1 << 63]), None);
    assert_eq!(Action::from_words([0x61, 0x61, 0, 1 << 63]), None);
}
