extern crate std;

use crate::{Dialog, Entry, Item, MAX_NAME, check, clean, directory_of};
use alloc::{string::String, vec::Vec};

#[test]
fn cleans_names() {
    for (from, to) in [
        ("hello.zip", "hello.zip"),
        ("two words.txt", "two words.txt"),
        ("größe 你好.pdf", "größe 你好.pdf"),
        // Out of the directory.
        ("../../.config/fish/config.fish", "config.fish"),
        ("/etc/hostname", "hostname"),
        ("C:\\Windows\\a.exe", "a.exe"),
        ("..\\..\\b", "b"),
        ("a/", "download"),
        ("..", "download"),
        (".", "download"),
        ("", "download"),
        (" \t\n", "download"),
        // Hidden, or an option of a command.
        (".bashrc", "bashrc"),
        ("-rf", "rf"),
        (" . -- .x ", "x"),
        ("a-b.c", "a-b.c"),
        // Not what it looks like.
        ("song\u{202e}3pm.elf", "song3pm.elf"),
        ("a\u{200b}b\u{7}c\0d\n.txt", "abcd.txt"),
        ("a\u{a0}b", "a b"),
    ] {
        assert_eq!(clean(from.as_bytes()), to, "{from:?}");
    }
    assert_eq!(clean(b"a\xff.txt"), "a\u{fffd}.txt");
}

#[test]
fn shortens_names() {
    let long = "ä".repeat(500);
    let name = clean(&[long.as_bytes(), b".tar.gz"].concat());
    assert!(name.len() <= 120 && name.ends_with("ä.gz"), "{name}");
    let name = clean(&[b"a.", long.as_bytes()].concat());
    assert!(name.len() <= 120 && name.starts_with("a.ä"), "{name}");
}

#[test]
fn whatever_it_cleans_is_fine() {
    // Every mix of a few bad pieces.
    let pieces = [
        "/", "\\", "..", ".", "-", " ", "\0", "\u{202e}", "a", "\u{feff}",
    ];
    for i in 0..pieces.len().pow(4) {
        let at = |n: u32| pieces[i / pieces.len().pow(n) % pieces.len()];
        let name = clean([at(0), at(1), at(2), at(3)].concat().as_bytes());
        assert_eq!(check(&name), Ok(()));
        assert!(!name.starts_with(['.', '-', ' ']), "{name:?}");
        assert_eq!(clean(name.as_bytes()), name);
    }
}

#[test]
fn checks_names() {
    for name in ["a", ".hidden", "...", &"x".repeat(MAX_NAME)] {
        assert_eq!(check(name), Ok(()));
    }
    for name in ["", ".", "..", "a/b", "/", "a\0", &"x".repeat(MAX_NAME + 1)] {
        assert!(check(name).is_err(), "{name:?}");
    }
}

#[test]
fn starts_where_a_path_is() {
    for (path, directory) in [
        ("a.txt", ""),
        ("d/a.txt", "d"),
        ("d/e f/a.txt", "d/e f"),
        ("", ""),
        // Those don't come from anything that someone typed.
        ("/etc/a", ""),
        ("../you/a", ""),
        ("d/../../a", ""),
        ("d//a", ""),
        (".config/fish/a", ""),
        ("d/.git/a", ""),
    ] {
        assert_eq!(directory_of(path.as_bytes()), directory, "{path:?}");
    }
    assert_eq!(directory_of(b"\xff/a"), "");
}

fn state(entry: &Entry) -> (&str, usize, usize) {
    (entry.text(), entry.cursor(), entry.selected())
}

#[test]
fn edits_text() {
    let mut entry = Entry::new("a.tar".into());
    assert_eq!(state(&entry), ("a.tar", 1, 1));
    entry.insert("ü");
    entry.insert("b\n");
    assert_eq!(state(&entry), ("üb.tar", 3, 0));
    entry.backspace();
    entry.backspace();
    entry.backspace();
    assert_eq!(state(&entry), (".tar", 0, 0));
    entry.delete();
    entry.end();
    entry.right();
    entry.delete();
    assert_eq!(state(&entry), ("tar", 3, 0));
    entry.left();
    entry.insert("ö");
    entry.left();
    entry.right();
    assert_eq!(state(&entry), ("taör", 4, 0));
    entry.home();
    entry.left();
    assert_eq!(state(&entry), ("taör", 0, 0));

    // Selected text goes at once, unless someone moves first.
    let mut entry = Entry::new("name.txt".into());
    entry.backspace();
    assert_eq!(state(&entry), (".txt", 0, 0));
    let mut entry = Entry::new("name".into());
    entry.left();
    entry.delete();
    assert_eq!(state(&entry), ("nam", 3, 0));
    let mut entry = Entry::new("name".into());
    entry.delete();
    assert_eq!(state(&entry), ("", 0, 0));
    assert_eq!(state(&Entry::new(".hidden".into())), (".hidden", 7, 7));
}

fn item(name: &str, is_directory: bool) -> Item {
    Item {
        name: name.into(),
        is_directory,
    }
}

#[test]
fn walks_through_directories() {
    let mut dialog = Dialog::new("netsurf".into(), b"../x.zip", "Downloads");
    assert_eq!(dialog.directory(), "Downloads");
    assert_eq!(dialog.file().unwrap(), "Downloads/x.zip");
    let all = [
        ("b", false),
        (".git", true),
        ("Z", true),
        ("A", false),
        ("c", true),
    ];
    dialog.show(all.map(|(name, is)| item(name, is)).into());
    let names: Vec<_> = dialog.items().iter().map(|item| &*item.name).collect();
    assert_eq!(names, ["c", "Z", "A", "b"]);

    // Files only give their name.
    assert!(!dialog.choose(2) && !dialog.choose(9));
    assert_eq!(dialog.file().unwrap(), "Downloads/A");
    assert!(dialog.choose(0));
    assert_eq!(dialog.file().unwrap(), "Downloads/c/A");
    for _ in 0..5 {
        dialog.go_up();
    }
    assert!(dialog.is_at_top());
    assert_eq!(dialog.directory(), "");
    assert_eq!(dialog.file().unwrap(), "A");
}

#[test]
fn opens_what_is_there() {
    let mut dialog = Dialog::to_open("editor".into(), "");
    assert!(dialog.opens() && dialog.is_at_top() && dialog.name.text().is_empty());
    assert_eq!(dialog.file(), None);
    dialog.show([item("a.txt", false), item("d", true)].into());
    assert!(dialog.choose(0) && !dialog.choose(1));
    assert_eq!(dialog.file().unwrap(), "d/a.txt");
    let dialog = Dialog::to_open("editor".into(), "a/b");
    assert_eq!(dialog.directory(), "a/b");
    assert!(!Dialog::new("editor".into(), b"x", "").opens());
    let mut dialog = Dialog::to_open_named("nano".into(), b"d/a.txt", "d");
    assert!(dialog.opens());
    assert_eq!(dialog.file().unwrap(), "d/a.txt");
    for suggestion in ["", "d/"] {
        let dialog = Dialog::to_open_named("nano".into(), suggestion.as_bytes(), "d");
        assert!(dialog.name.text().is_empty() && dialog.directory() == "d");
    }
}

#[test]
fn says_what_happens_to_a_file() {
    let mut dialog = Dialog::new("nano".into(), b"x", "");
    dialog.ask_to_replace();
    assert!(!dialog.keeps() && dialog.message().starts_with("Replace the x "));
    let mut dialog = dialog.keeping();
    dialog.ask_to_replace();
    assert!(dialog.keeps() && dialog.message().starts_with("Change the x "));
}

#[test]
fn asks_again_for_another_file() {
    let mut dialog = Dialog::new("netsurf".into(), b"x", "Downloads");
    dialog.show([item("d", true)].into());
    for change in [
        |dialog: &mut Dialog| dialog.go_up(),
        |dialog: &mut Dialog| assert!(dialog.choose(0)),
        |dialog: &mut Dialog| dialog.changed(),
    ] {
        dialog.ask_to_replace();
        assert!(dialog.asks_to_replace() && dialog.message().contains("x"));
        change(&mut dialog);
        assert!(!dialog.asks_to_replace() && dialog.message().is_empty());
    }
    dialog.ask_to_replace();
    dialog.name = Entry::new(String::new());
    assert_eq!(dialog.file(), None);
    assert!(!dialog.asks_to_replace() && !dialog.message().is_empty());
}

#[test]
fn picks_a_directory() {
    let mut dialog = Dialog::to_open_directory("ark".into(), "");
    let item = |name: &str, is_directory| Item {
        name: name.into(),
        is_directory,
    };
    dialog.show([item("a.txt", false), item("Photos", true)].into());
    assert_eq!(dialog.file(), None, "not all of the user's own one");
    assert!(!dialog.choose(1));
    assert_eq!(dialog.name.text(), "", "a file is nothing to pick");
    assert!(dialog.choose(0));
    assert_eq!(dialog.file().as_deref(), Some("Photos"));
}

mod desktop {
    use super::*;
    use crate::desktop::{NAME, Outcome, read, show};
    use bus_core::{
        value::Value,
        wire::{Kind, Message},
    };

    const HOME: &str = "/var/home/me";

    fn options(call: &Message) -> Vec<(String, String)> {
        let mut reader = call.reader();
        for _ in 0..4 {
            reader.string().unwrap();
        }
        let mut all = Vec::new();
        reader
            .dictionary(|key, kind, mut value| {
                let value = match kind {
                    "s" => value.string().unwrap(),
                    "a(ssa(ss)s)" if value.u32().unwrap() == 0 => "none",
                    "b" => {
                        if value.u32().unwrap() == 1 {
                            "yes"
                        } else {
                            "no"
                        }
                    }
                    "ay" => str::from_utf8(value.bytes().unwrap()).unwrap(),
                    other => panic!("{other}"),
                };
                all.push((key.into(), value.into()));
            })
            .unwrap();
        all
    }

    fn option(key: &str, value: &str) -> (String, String) {
        (key.into(), value.into())
    }

    #[test]
    fn asks_the_desktop() {
        let dialog = Dialog::to_open("nano".into(), "Documents/old");
        let call = show(&dialog, HOME, 3);
        // What goes over the bus has to be what others read there.
        let call = Message::read(&call.write()).unwrap();
        assert_eq!(call.signature, "osssa{sv}");
        assert_eq!(call.member.as_deref(), Some("OpenFile"));
        let handle = "/org/freedesktop/portal/desktop/request/minux/3";
        assert_eq!(call.text(0), Some((handle, true)));
        assert_eq!(call.text(3), Some(("nano wants to open a file", false)));
        let folder = option("current_folder", "/var/home/me/Documents/old\0");
        assert_eq!(options(&call), [folder]);
        let close = bus_core::desktop::close(NAME, 3);
        assert_eq!(close.path.as_deref(), Some(handle));

        let mut dialog = Dialog::new("netsurf".into(), b"a b.zip", "");
        dialog.say("The disk is full.");
        let call = show(&dialog, HOME, 4);
        let call = Message::read(&call.write()).unwrap();
        assert_eq!(call.member.as_deref(), Some("SaveFile"));
        let title = "The disk is full. netsurf wants to save a file";
        assert_eq!(call.text(3), Some((title, false)));
        let folder = option("current_folder", "/var/home/me\0");
        assert_eq!(options(&call), [folder, option("current_name", "a b.zip")]);
    }

    fn answer(code: u32, uris: &[&str]) -> Outcome {
        answer_for(code, uris, false)
    }

    fn answer_for(code: u32, uris: &[&str], is_directory: bool) -> Outcome {
        let uris = uris.iter().map(|uri| Value::text(uri)).collect();
        let results = [
            ("writable", Value::Bool(true)),
            ("uris", Value::List("s", uris)),
        ];
        let results = results.map(|(key, value)| Value::entry(Value::text(key), value.variant()));
        let answer = Message::new(Kind::Return)
            .with_number(code)
            .with(&Value::List("{sv}", results.into()));
        read(&answer, HOME, is_directory)
    }

    #[test]
    fn takes_only_files_of_the_user() {
        for (uri, path) in [
            ("file:///var/home/me/a.txt", "a.txt"),
            ("file:///var/home/me/D/two%20w%C3%B6rds", "D/two wörds"),
            ("file:///var/home/me/.bashrc", ".bashrc"),
        ] {
            assert_eq!(answer(0, &[uri]), Outcome::Picked(path.into()), "{uri}");
        }
        for uri in [
            "file:///etc/hostname",
            "file:///var/home/me",
            "file:///var/home/me/",
            "file:///var/home/me/D/",
            "file:///var/home/melanie/a",
            "file:///var/home/me/../melanie/a",
            "file:///var/home/me/D/%2e%2e/%2e%2e/melanie/a",
            "file:///var/home/me//a",
            "file:///var/home/me/D/..",
            "file:///var/home/me/.config/fish/config.fish",
            "file:///var/home/me/a%00b",
            "file:///var/home/me/a%f",
            "file:///var/home/me/%ff",
            "file://host/var/home/me/a",
            "trash:/a",
            "",
        ] {
            assert_eq!(answer(0, &[uri]), Outcome::Elsewhere, "{uri}");
        }
    }

    #[test]
    fn asks_for_a_directory() {
        let dialog = Dialog::to_open_directory("ark".into(), "Documents");
        let call = show(&dialog, HOME, 1);
        let call = Message::read(&call.write()).unwrap();
        assert_eq!(call.member.as_deref(), Some("OpenFile"));
        assert_eq!(call.text(3), Some(("ark wants to use a folder", false)));
        let folder = option("current_folder", "/var/home/me/Documents\0");
        let directory = option("directory", "yes");
        assert_eq!(
            options(&call),
            [folder, directory, option("choices", "none")]
        );

        for uri in ["file:///var/home/me/D/two", "file:///var/home/me/D/two/"] {
            assert_eq!(answer_for(0, &[uri], true), Outcome::Picked("D/two".into()));
        }
        for uri in [
            "file:///var/home/me",
            "file:///var/home/me/",
            "file:///var/home/me/.config",
            "file:///var/home/me/.config/fish/",
            "file:///var/home/me/D//",
            "file:///var/home/me/..",
            "file:///usr",
        ] {
            assert_eq!(answer_for(0, &[uri], true), Outcome::Elsewhere, "{uri}");
        }
    }

    #[test]
    fn hears_a_no() {
        assert_eq!(answer(1, &[]), Outcome::Cancelled);
        assert_eq!(answer(2, &["file:///var/home/me/a"]), Outcome::Failed);
        assert_eq!(answer(0, &[]), Outcome::Failed);
        assert_eq!(
            read(&Message::new(Kind::Return), HOME, false),
            Outcome::Failed
        );
        for (name, outcome) in [
            ("ServiceUnknown", Outcome::NotThere),
            ("NoReply", Outcome::Failed),
        ] {
            let mut error = Message::new(Kind::Error);
            error.error = Some(["org.freedesktop.DBus.Error.", name].concat());
            assert_eq!(read(&error, HOME, false), outcome);
        }
    }
}
