extern crate std;

use super::*;
use std::{string::String, vec::Vec};

/// What a command makes of a line, or else its exit code, what it prints and what it complains.
fn try_read<'a, A: Arguments<'a>>(line: &'a str) -> Result<A, (u64, String, String)> {
    let (mut results, mut problems) = (String::new(), String::new());
    let words = line.split_whitespace().map(str::as_bytes);
    let read = read(words, &mut results, &mut problems);
    read.map_err(|code| (code, results, problems))
}

#[test]
fn understands_what_people_type() {
    let action = Some(ServiceAction::Restart { name: "net" });
    assert_eq!(try_read("restart net"), Ok(Service { action }));
    let action = Some(ServiceAction::Stop { name: "net" });
    assert_eq!(try_read("stop net"), Ok(Service { action }));
    let action = Some(ServiceAction::Start { name: "net" });
    assert_eq!(try_read("start net"), Ok(Service { action }));
    assert_eq!(try_read(""), Ok(Service { action: None }));
    assert_eq!(try_read(""), Ok(Poweroff {}));
    for (line, count) in [
        ("a.example", 4),
        ("-c 2 a.example", 2),
        ("a.example -c2", 2),
    ] {
        let host = "a.example";
        assert_eq!(try_read(line), Ok(Ping { count, host }), "{line}");
    }
    let action = Some(PermissionsAction::Forget { name: "cat" });
    assert_eq!(try_read("forget cat"), Ok(Permissions { action }));
    for line in ["add --manages bob", "add bob --manages"] {
        let action = Some(UserAction::Add {
            name: "bob",
            manages: true,
            with_home: false,
        });
        assert_eq!(try_read(line), Ok(User { action }), "{line}");
    }
    assert_eq!(try_read("7"), Ok(Snake { seed: Some(7) }));
    let remote = |line| match try_read(line) {
        Ok(Hatpak {
            action: HatpakAction::Remote { action },
        }) => action,
        _ => panic!("{line}"),
    };
    assert_eq!(remote("remote"), None);
    assert_eq!(remote("remote list"), Some(RemoteAction::List));
    let (name, address) = ("a", "https://a.example");
    let add = Some(RemoteAction::Add { name, address });
    assert_eq!(remote("remote add a https://a.example"), add);
    for line in ["install -y a.hatpak", "install a.hatpak --yes"] {
        let (yes, what, program) = (true, "a.hatpak", None);
        let action = HatpakAction::Install {
            yes,
            user: false,
            system: false,
            what,
            program,
        };
        assert_eq!(try_read(line), Ok(Hatpak { action }), "{line}");
    }
    let (yes, what, program) = (false, "a", Some("b"));
    let action = HatpakAction::Install {
        yes,
        user: false,
        system: true,
        what,
        program,
    };
    assert_eq!(try_read("install --system a b"), Ok(Hatpak { action }));
    let remove = try_read::<Hatpak>("remove --keep-data a b");
    assert!(remove.is_ok());
    assert_eq!(try_read("uninstall --keep-data a b"), remove);
    let (icon, file) = (true, "a.hatpak");
    let action = HatpakAction::Show { icon, file };
    assert_eq!(try_read("show --icon a.hatpak"), Ok(Hatpak { action }));
    let names: Printenv = try_read("A B").unwrap();
    assert_eq!(names.names.iter().collect::<Vec<_>>(), [b"A", b"B"]);
}

#[test]
fn explains_mistakes() {
    for (code, results, problems) in [
        try_read::<Service>("restrat net").unwrap_err(),
        try_read::<Service>("restart").unwrap_err(),
        try_read::<Poweroff>("now").unwrap_err(),
        try_read::<Ping>("-c 0 a.example").unwrap_err(),
        try_read::<Ping>("").unwrap_err(),
        try_read::<Snake>("fast").unwrap_err(),
        try_read::<Hatpak>("").unwrap_err(),
        try_read::<Hatpak>("remove").unwrap_err(),
        try_read::<User>("remove bob --manages").unwrap_err(),
        try_read::<User>("add a b").unwrap_err(),
        try_read::<Logout>("now").unwrap_err(),
        try_read::<Permissions>("forget").unwrap_err(),
    ] {
        assert_eq!((code, results.as_str()), (MISTAKE, ""));
        assert!(problems.contains("\n\nUsage: "), "{problems}");
    }
}

#[test]
fn helps() {
    let (code, results, problems) = try_read::<Ping>("--help").unwrap_err();
    assert_eq!((code, problems.as_str()), (0, ""));
    assert!(
        results.contains("Usage: ping [OPTIONS] <HOST>"),
        "{results}"
    );
}

#[test]
fn says_how_it_went() {
    for (answer, code, expected) in [(Ok(()), 0, ""), (Err("no"), 1, "poweroff: no\n")] {
        let (mut results, mut problems) = (String::new(), String::new());
        let words = core::iter::empty();
        let ended = run(words, &mut results, &mut problems, |_: Poweroff| answer);
        assert_eq!((ended, problems.as_str()), (code, expected));
    }
}
