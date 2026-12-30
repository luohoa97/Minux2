use super::*;
use accounts_protocol::{ADD, Action, REMOVE, flags};
use alloc::format;

/// With a password, so the first user can manage others.
fn first() -> Accounts {
    let mut accounts = Accounts::first();
    let hash = Hash::new(b"right", &[3; SALT]);
    accounts.set_password("me", hash).unwrap();
    accounts
}

fn with_bob() -> Accounts {
    let mut accounts = first();
    let hash = Hash::new(b"secret", &[7; SALT]);
    assert!(hash.is_some());
    let added = accounts.add("me", "bob", false, Home::Plain, hash);
    assert_eq!(added, Ok(()));
    accounts
}

#[test]
fn starts_with_one_user_who_needs_no_login() {
    let accounts = Accounts::first();
    assert_eq!(accounts.without_asking().unwrap().name, "me");
    assert_eq!(
        accounts.write(),
        "next 1001\nuser me 1000 manages home plain\n"
    );
}

#[test]
fn asks_with_a_password_or_two_users() {
    let mut accounts = Accounts::first();
    let hash = Hash::new(b"x", &[1; SALT]);
    accounts.set_password("me", hash).unwrap();
    assert_eq!(accounts.without_asking(), None);
    accounts.set_password("me", None).unwrap();
    assert!(accounts.without_asking().is_some());
    accounts.set_home("me", Home::Moving).unwrap();
    assert_eq!(accounts.without_asking(), None);
    accounts.add("me", "bob", false, Home::Plain, None).unwrap();
    assert_eq!(accounts.without_asking(), None);
}

#[test]
fn checks_passwords() {
    let accounts = with_bob();
    let bob = accounts.find("bob").unwrap();
    assert!(bob.lets_in(b"secret"));
    assert!(!bob.lets_in(b"Secret"));
    assert!(!bob.lets_in(b""));
    let me = accounts.find("me").unwrap();
    assert!(me.lets_in(b"right"));
    assert!(!me.lets_in(b"secret"));
    let alone = Accounts::first();
    let alone = alone.find("me").unwrap();
    assert!(alone.lets_in(b"") && !alone.lets_in(b"secret"));
    assert_eq!(Hash::new(b"", &[0; SALT]), None);
    // The salt makes the same password look different.
    assert_ne!(Hash::new(b"a", &[0; SALT]), Hash::new(b"a", &[1; SALT]));
}

#[test]
fn reads_what_it_writes() {
    let accounts = with_bob();
    assert_eq!(Accounts::read(&accounts.write()), Ok(accounts));
}

#[test]
fn never_reads_a_part() {
    let text = with_bob().write();
    let whole_lines = text.match_indices('\n').map(|(i, _)| i + 1);
    let whole_lines: Vec<_> = whole_lines.collect();
    for end in 0..text.len() {
        // Without the last lines, it's another list, which nothing here can notice. A file
        // gets replaced as a whole, so that doesn't happen.
        let is_list = whole_lines[1..].contains(&end);
        assert_eq!(Accounts::read(&text[..end]).is_ok(), is_list, "{end}");
    }
}

#[test]
fn finds_mistakes() {
    let me = "user me 1000 manages home plain\n";
    for (text, line) in [
        (String::new(), 1),
        (me.into(), 1),
        ("next 1001\n".into(), 2),
        (format!("next 1000\n{me}"), 2),
        (format!("next 0999\n{me}"), 1),
        (format!("next 1003\n{me}{me}"), 3),
        (format!("next 1003\n{me}user bob 1000 home plain\n"), 3),
        (format!("next 1003\n{me}\n"), 3),
        ("next 1003\nuser me 1000 home plain\n".into(), 3),
        ("next 1003\nuser me 1000 manages home strange\n".into(), 2),
        ("next 1003\nuser ../a 1000 manages home plain\n".into(), 2),
        (
            "next 1003\nuser me 1000 manages home plain password\n".into(),
            2,
        ),
        (
            "next 1003\nuser me 1000 manages home plain password x\n".into(),
            2,
        ),
        (
            "next 1003\nuser me 1000 manages home plain more\n".into(),
            2,
        ),
    ] {
        assert_eq!(Accounts::read(&text), Err(Problem(line)), "{text}");
    }
}

#[test]
fn only_those_who_manage_change_others() {
    let mut accounts = with_bob();
    let add = |accounts: &mut Accounts, who: &str, name: &str| {
        accounts.add(who, name, false, Home::Plain, None)
    };
    assert_eq!(add(&mut accounts, "bob", "eve"), Err(Answer::NotAllowed));
    assert_eq!(accounts.remove("bob", "me"), Err(Answer::NotAllowed));
    assert_eq!(add(&mut accounts, "me", "bob"), Err(Answer::Exists));
    for name in ["", "..", "a/b", "Bob", "1st", "seventeen-letters", "é"] {
        assert_eq!(
            add(&mut accounts, "me", name),
            Err(Answer::BadName),
            "{name}"
        );
    }
    assert_eq!(accounts.remove("me", "me"), Err(Answer::IsHere));
    assert_eq!(accounts.remove("me", "eve"), Err(Answer::Unknown));
    assert_eq!(accounts.remove("me", "bob").unwrap().number, 1001);
}

#[test]
fn numbers_are_never_used_again() {
    let mut accounts = with_bob();
    accounts.remove("me", "bob").unwrap();
    accounts.add("me", "eve", false, Home::Plain, None).unwrap();
    assert_eq!(accounts.find("eve").unwrap().number, 1002);
}

#[test]
fn has_an_end() {
    let mut accounts = first();
    for i in 1..MAX_USERS {
        let name = format!("user{i}");
        accounts.add("me", &name, false, Home::Plain, None).unwrap();
    }
    let more = accounts.add("me", "more", false, Home::Plain, None);
    assert_eq!(more, Err(Answer::TooMany));
}

#[test]
fn an_encrypted_home_has_the_only_password() {
    let mut accounts = with_bob();
    accounts
        .add("me", "eve", false, Home::Encrypted, None)
        .unwrap();
    let text = accounts.write();
    assert!(text.ends_with("\nuser eve 1002 home encrypted\n"));
    assert_eq!(Accounts::read(&text).as_ref(), Ok(&accounts));
    let eve = accounts.find("eve").unwrap();
    assert!(eve.has_password() && eve.user().is_encrypted);
    assert!(!eve.lets_in(b""));
    assert_eq!(User::from_words(eve.user().words()), eve.user());
    // A password beside it could be another one.
    let hash = Hash::new(b"x", &[1; SALT]).unwrap();
    let two = text.replace(
        "encrypted",
        &format!("encrypted password {}", hash.as_str()),
    );
    assert_eq!(Accounts::read(&two), Err(Problem(4)));
}

#[test]
fn slows_down_guessing() {
    let (bob, eve) = (Name::new("bob"), Name::new("eve"));
    let mut attempts = Attempts::default();
    for _ in 0..5 {
        assert!(attempts.may_try(bob, 1000));
        attempts.was_wrong(bob, 1000);
    }
    assert!(!attempts.may_try(bob, 30_999));
    assert_eq!(attempts.left(bob, 30_999), 1);
    assert!(attempts.may_try(eve, 1000));
    assert_eq!(attempts.left(eve, 1000), 0);
    assert!(attempts.may_try(bob, 31_000));
    // From then on, each try has its own wait, up to the longest.
    attempts.was_wrong(bob, 31_000);
    assert!(!attempts.may_try(bob, 90_999));
    assert!(attempts.may_try(bob, 91_000));
    for _ in 0..100 {
        attempts.was_wrong(bob, 100_000);
    }
    assert!(!attempts.may_try(bob, 999_999));
    assert!(attempts.may_try(bob, 1_000_000));
    attempts.forget(bob);
    assert!(attempts.may_try(bob, 0));
}

#[test]
fn a_restart_does_not_end_the_wait() {
    let (bob, eve) = (Name::new("bob"), Name::new("eve"));
    let mut attempts = Attempts::default();
    assert_eq!(attempts.write(), "");
    for _ in 0..6 {
        attempts.was_wrong(bob, 500_000);
    }
    attempts.was_wrong(eve, 500_000);
    assert_eq!(attempts.write(), "bob 6\neve 1\n");

    // The clock starts over, and so does the wait of a minute.
    let mut attempts = Attempts::read(&attempts.write(), 2000).unwrap();
    assert!(!attempts.may_try(bob, 61_999));
    assert!(attempts.may_try(bob, 62_000));
    assert!(attempts.may_try(eve, 2000));
    // The next wait is longer, as if nothing happened.
    attempts.was_wrong(bob, 62_000);
    assert!(!attempts.may_try(bob, 181_999));
    assert!(attempts.may_try(bob, 182_000));

    assert!(attempts.forget(bob));
    assert!(!attempts.forget(bob));
    assert_eq!(attempts.write(), "eve 1\n");

    // Nobody ever waits longer than 15 minutes.
    let most = Attempts::read("bob 4294967295\n", 0).unwrap();
    assert!(most.may_try(bob, 900_000));
    for bad in ["bob", "bob x", "bob -1", "Bob 1", " 1", "bob 1 2", "\n"] {
        assert!(Attempts::read(bad, 0).is_none(), "{bad}");
    }
}

#[test]
fn knows_what_is_dangerous() {
    let action = |what, flags| Action::User {
        name: Name::new("bob"),
        what,
        flags,
    };
    assert!(!action(ADD, 0).is_dangerous());
    assert!(action(ADD, flags::MANAGES).is_dangerous());
    assert!(action(ADD, flags::WITH_HOME).is_dangerous());
    assert!(action(REMOVE, 0).is_dangerous());
    let remove = action(REMOVE, flags::WITH_HOME);
    assert_eq!(Action::from_words(remove.words()), Some(remove));
    assert_eq!(Action::from_words([0; 4]), None);
}

#[test]
fn who_manages_needs_a_password() {
    let mut accounts = Accounts::first();
    let add = |accounts: &mut Accounts, name: &str, home, password| {
        accounts.add("me", name, true, home, password)
    };
    let first = Err(Answer::SetPasswordFirst);
    assert_eq!(add(&mut accounts, "bob", Home::Encrypted, None), first);
    assert_eq!(accounts.may_manage("me"), first);
    assert!(accounts.manages("me"));
    accounts.set_home("me", Home::Moving).unwrap();
    assert_eq!(accounts.may_manage("me"), Ok(()));
    let none = add(&mut accounts, "bob", Home::Plain, None);
    assert_eq!(none, Err(Answer::NeedsPassword));
    assert_eq!(add(&mut accounts, "bob", Home::Encrypted, None), Ok(()));
    assert_eq!(accounts.may_manage("eve"), Err(Answer::NotAllowed));
}

#[test]
fn a_home_is_plain_until_it_moved() {
    let mut accounts = first();
    let before = accounts.write();
    accounts.set_home("me", Home::Moving).unwrap();
    let me = accounts.find("me").unwrap();
    assert!(me.has_password() && !me.user().is_encrypted);
    // The old password is only for older versions.
    assert!(!me.lets_in(b"right") && !me.lets_in(b""));
    assert_eq!(accounts.write(), before);
    accounts.set_home("me", Home::Encrypted).unwrap();
    assert_eq!(
        accounts.write(),
        "next 1001\nuser me 1000 manages home encrypted\n"
    );
}
