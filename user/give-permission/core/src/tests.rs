extern crate std;

use crate::{Program, Record, list, parse, question, question_about};
use accounts_protocol::{ADD, Action, Name, REMOVE, flags};
use alloc::{string::String, vec::Vec};
use std::format;

const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn program(name: &str, path: &str) -> Option<Program> {
    let text = format!("id {ID}\nname {name}\npath {path}\nnetwork");
    parse(&text).map(|(program, _)| program)
}

#[test]
fn says_what_a_program_wants() {
    let game = program("game", "~/Downloads/game").unwrap();
    let ask = |want: &str, record: Option<&Record>| question(&game, want, record).unwrap();
    let start = "Allow game to do this?\nA downloaded program: ~/Downloads/game\n";
    assert_eq!(
        ask("network internet", None),
        format!("{start}\nUse the internet")
    );
    assert_eq!(
        ask("directory ~/Documents", None),
        format!("{start}\nSee, change and delete everything in ~/Documents")
    );
    assert!(ask("directory ~", None).contains("all your files"));
    for (want, all) in [
        ("directory ~ read", "all your files"),
        ("directory ~/A read", "~/A"),
    ] {
        let text = ask(want, None);
        assert!(
            text.contains(all) && text.contains("can't change"),
            "{text}"
        );
        assert!(!text.contains("delete"), "{text}");
    }

    // It warns when the program gets both.
    let mut record = Record::new(game.clone());
    record.set("directory ~/A", true);
    let has_warning = |text: String| !text.lines().nth(2).unwrap().is_empty();
    assert!(has_warning(ask("network internet", Some(&record))));
    assert!(!has_warning(ask("directory ~/B", Some(&record))));
    record.set("directory ~/A", false);
    assert!(!has_warning(ask("network internet", Some(&record))));
    record.set("network internet", true);
    assert!(has_warning(ask("directory ~/B", Some(&record))));
}

#[test]
fn only_asks_what_makes_sense() {
    // A line has to be exactly what it stands for.
    for wants in [
        "",
        "window\nsound",
        "power",
        "network all",
        "directory /etc",
        "what?",
        "network\npower",
        " network",
        "directory ~/",
        "directory ~/.ssh",
        "directory ~/Programs",
        "directory ~/.local/programs",
    ] {
        let text = format!("id {ID}\nname game\npath /x\n{wants}");
        assert_eq!(parse(&text), None, "{wants}");
    }
    let text = format!("id {ID}\nname game\npath /x\nnetwork\ndirectory ~\n");
    assert_eq!(parse(&text).unwrap().1, ["network", "directory ~"]);
    for name in ["", "a b", "Allow", "gäme", "a\u{202e}b", &"x".repeat(33)] {
        let is_fine = name == "Allow";
        assert_eq!(program(name, "/x").is_some(), is_fine, "{name}");
    }
    let bad = [
        "",
        "id",
        "id 12\nname a\npath b\nnetwork",
        "name a\npath b\nnetwork",
    ];
    for text in bad {
        assert_eq!(parse(text), None, "{text}");
    }
    // It names a file.
    let long = "../".repeat(22);
    let text = format!("id {}\nname a\npath b\nnetwork", &long[..64]);
    assert_eq!(parse(&text), None);
}

#[test]
fn shows_paths_as_they_are() {
    let path = |path: &str| program("a", path).unwrap().path;
    assert_eq!(path("~/größe/a b"), "~/größe/a b");
    assert_eq!(path("~/a\u{202e}b\tc"), "~/a?b?c");
    let long = path(&format!("~/{}/end", "x".repeat(100)));
    assert_eq!(long.chars().count(), 56);
    assert!(long.starts_with("…x") && long.ends_with("x/end"));
}

#[test]
fn a_yes_covers_what_is_inside() {
    let mut record = Record::new(program("game", "/x").unwrap());
    assert_eq!(record.answer("directory ~/A"), None);
    record.set("directory ~/A/B", false);
    record.set("directory ~/AB", false);
    assert_eq!(record.answer("directory ~/A/B"), Some(false));
    // A no is only about that.
    assert_eq!(record.answer("directory ~/A/B/C"), None);
    assert_eq!(record.answer("directory ~/A"), None);
    record.set("directory ~/A", true);
    assert_eq!(record.answer("directory ~/A"), Some(true));
    assert_eq!(record.answer("directory ~/A/B"), Some(true));
    assert_eq!(record.answer("directory ~/AB"), Some(false));
    assert_eq!(record.answer("directory ~"), None);
    record.set("directory ~", true);
    assert_eq!(record.answer("directory ~/AB"), Some(true));
    assert_eq!(record.answer("directory ~/Else"), Some(true));
    assert_eq!(record.answer("network internet"), None);
    // One kind of network says nothing about the other.
    record.set("network", true);
    assert_eq!(record.answer("network internet"), None);
    record.set("directory ~", false);
    assert_eq!(record.answer("directory ~/A"), None);
}

#[test]
fn a_yes_to_reading_is_none_to_writing() {
    let mut record = Record::new(program("game", "/x").unwrap());
    record.set("directory ~/A/B", false);
    record.set("directory ~/A/B read", false);
    record.set("directory ~/A read", true);
    assert_eq!(record.answer("directory ~/A read"), Some(true));
    assert_eq!(record.answer("directory ~/A/B read"), Some(true));
    assert_eq!(record.answer("directory ~/A/B"), Some(false));
    assert_eq!(record.answer("directory ~/A"), None);
    assert_eq!(record.answer("directory ~ read"), None);
    assert_eq!(Record::parse(ID, &record.text()), Some(record.clone()));
    record.set("directory ~ read", true);
    assert_eq!(record.answer("directory ~/C read"), Some(true));
    assert_eq!(record.answer("directory ~/C"), None);
    // The other way around, there is nothing left to ask.
    record.set("directory ~/A", true);
    assert_eq!(record.answer("directory ~/A read"), Some(true));
    assert_eq!(record.answer("directory ~/A/B"), Some(true));
}

#[test]
fn keeps_answers() {
    let mut record = Record::new(program("game", &"é".repeat(99)).unwrap());
    record.set("directory ~/Documents", true);
    record.set("network www", false);
    let text = record.text();
    assert_eq!(Record::parse(ID, &text), Some(record));
    assert_eq!(Record::parse(&ID.replace('0', "1"), &text), None);
    // The power can go at any time.
    for end in (0..text.len()).filter(|end| text.is_char_boundary(*end)) {
        assert_eq!(Record::parse(ID, &text[..end]), None, "{end}");
    }
    let wrong = text.replace("yes directory ~/Documents", "yes power");
    assert_eq!(Record::parse(ID, &wrong), None);
}

#[test]
fn lists_answers() {
    let record = |name, is_allowed| {
        let mut record = Record::new(program(name, "~/x").unwrap());
        record.set("network internet", true);
        record.set("directory ~/A", is_allowed);
        record
    };
    let text = list(&[record("tool", false), record("game", true)]);
    let lines: Vec<&str> = text.lines().collect();
    let expected = [
        "game\tyes\t~/x\tthe internet",
        "game\tyes\t~/x\t~/A",
        "tool\tyes\t~/x\tthe internet",
        "tool\tno\t~/x\t~/A",
    ];
    assert_eq!(lines, expected);
}

#[test]
fn asks_about_actions() {
    let action = |what, flags| Action::User {
        name: Name::new("bob"),
        what,
        flags,
    };
    let text = question_about(action(REMOVE, flags::WITH_HOME));
    assert_eq!(text.lines().next(), Some("Remove the user bob?"));
    assert_eq!(text.lines().count(), 4);
    assert!(text.contains("all files"));
    let text = question_about(action(REMOVE, 0));
    assert_eq!(text.lines().nth(2), Some(""));
    let text = question_about(action(ADD, flags::MANAGES | flags::WITH_HOME));
    assert_eq!(text.lines().count(), 6);
}

mod window {
    use crate::window::{Outcome, read, show};
    use alloc::vec::Vec;
    use bus_core::{
        value::Value,
        wire::{Kind, Message},
    };

    #[test]
    fn asks_the_desktop() {
        let text =
            "Allow <b>x</b> & y to do this?\nA downloaded program: ~/x\nCareful.\nOne\nTwo <3";
        let call = Message::read(&show(text, 7).write()).unwrap();
        assert_eq!(call.member.as_deref(), Some("AccessDialog"));
        assert_eq!(call.signature, "osssssa{sv}");
        let handle = "/org/freedesktop/portal/desktop/request/minux/7";
        assert_eq!(call.text(0), Some((handle, true)));
        let mut reader = call.reader();
        let strings: Vec<_> = (0..6).map(|_| reader.string().unwrap()).collect();
        // The desktop shows the last one as it is.
        let title = "Allow &lt;b&gt;x&lt;/b&gt; &amp; y to do this?";
        let body = "One\nTwo <3\n\nCareful.";
        assert_eq!(
            strings[1..],
            ["", "", title, "A downloaded program: ~/x", body]
        );
        let mut labels = Vec::new();
        let read = reader.dictionary(|key, _, mut value| labels.push((key, value.string())));
        assert!(read.is_ok());
        assert_eq!(
            labels,
            [
                ("grant_label", Ok("Allow")),
                ("deny_label", Ok("Don't Allow"))
            ]
        );
    }

    #[test]
    fn only_a_clear_yes_counts() {
        let answer = |code| {
            let answer = Message::new(Kind::Return).with_number(code);
            read(&answer.with(&Value::List("{sv}", Vec::new())))
        };
        assert_eq!(answer(0), Outcome::Allowed);
        assert_eq!(answer(1), Outcome::Denied);
        assert_eq!(answer(2), Outcome::Nothing);
        assert_eq!(answer(3), Outcome::Nothing);
        // Something that isn't the answer to such a question.
        let strange = Message::new(Kind::Return).with_number(0);
        assert_eq!(read(&strange), Outcome::Nothing);
        let mut error = Message::new(Kind::Error);
        for (name, outcome) in [
            ("ServiceUnknown", Outcome::NotThere),
            ("NoReply", Outcome::Nothing),
        ] {
            error.error = Some(["org.freedesktop.DBus.Error.", name].concat());
            assert_eq!(read(&error), outcome);
        }
    }
}
