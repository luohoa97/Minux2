extern crate std;

use crate::{Question, Record, list};
use alloc::{string::String, vec::Vec};
use std::format;

const ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn question(name: &str, path: &str, wants: &str) -> Option<Question> {
    Question::parse(&format!("id {ID}\nname {name}\npath {path}\n{wants}"))
}

#[test]
fn says_what_a_program_wants() {
    let wants = "network internet\ndirectory ~/Documents\n";
    let both = question("game", "~/Downloads/game", wants).unwrap();
    assert_eq!(both.title(), "Allow game to do this?");
    assert_eq!(both.origin(), "A downloaded program: ~/Downloads/game");
    let lines = [
        "Use the internet",
        "See, change and delete everything in ~/Documents",
    ];
    assert_eq!(both.lines(), lines);
    assert_eq!(both.summary(), "the internet, ~/Documents");
    assert!(!both.warning().is_empty());
    for wants in ["network internet", "directory ~/A\ndirectory ~/B"] {
        assert_eq!(question("game", "/x", wants).unwrap().warning(), "");
    }
}

#[test]
fn only_asks_what_makes_sense() {
    // Without anything to say yes to, there is no question.
    for wants in [
        "",
        "window\nsound",
        "power",
        "network all",
        "directory /etc",
        "what?",
    ] {
        assert_eq!(question("game", "/x", wants), None, "{wants}");
    }
    for name in ["", "a b", "Allow", "gäme", "a\u{202e}b", &"x".repeat(33)] {
        let is_fine = name == "Allow";
        assert_eq!(question(name, "/x", "network").is_some(), is_fine, "{name}");
    }
    let bad = [
        "",
        "id",
        "id 12\nname a\npath b\nnetwork",
        "name a\npath b\nnetwork",
    ];
    for text in bad {
        assert_eq!(Question::parse(text), None, "{text}");
    }
    // It names a file.
    let long = "../".repeat(22);
    let text = format!("id {}\nname a\npath b\nnetwork", &long[..64]);
    assert_eq!(Question::parse(&text), None);
}

#[test]
fn shows_paths_as_they_are() {
    let path = |path: &str| question("a", path, "network").unwrap().path;
    assert_eq!(path("~/größe/a b"), "~/größe/a b");
    assert_eq!(path("~/a\u{202e}b\tc"), "~/a?b?c");
    let long = path(&format!("~/{}/end", "x".repeat(100)));
    assert_eq!(long.chars().count(), 56);
    assert!(long.starts_with("…x") && long.ends_with("x/end"));
}

#[test]
fn keeps_answers() {
    let wants = "directory ~/Documents\nnetwork www";
    let question = question("game", &"é".repeat(99), wants).unwrap();
    for is_allowed in [true, false] {
        let record = Record {
            question: question.clone(),
            is_allowed,
        };
        let text = record.text();
        assert_eq!(Record::parse(ID, &text), Some(record));
        assert_eq!(Record::parse(&ID.replace('0', "1"), &text), None);
        // The power can go at any time.
        for end in (0..text.len()).filter(|end| text.is_char_boundary(*end)) {
            assert_eq!(Record::parse(ID, &text[..end]), None, "{end}");
        }
    }
}

#[test]
fn lists_answers() {
    let record = |name, is_allowed| Record {
        question: question(name, "~/x", "network internet\ndirectory ~/A").unwrap(),
        is_allowed,
    };
    let text = list(&[record("tool", false), record("game", true)]);
    let lines: Vec<String> = text.lines().map(String::from).collect();
    let expected = [
        "game\tyes\t~/x\tthe internet, ~/A",
        "tool\tno\t~/x\tthe internet, ~/A",
    ];
    assert_eq!(lines, expected);
}
