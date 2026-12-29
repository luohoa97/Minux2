extern crate std;

use crate::{Builder, Environment, Full, Needs, Network, Page, SIZE};
use std::{string::String, vec::Vec};

fn texts<'a>(all: impl Iterator<Item = &'a core::ffi::CStr>) -> Vec<&'a str> {
    all.map(|text| text.to_str().unwrap()).collect()
}

#[test]
fn reads_what_was_written() {
    let mut builder = Builder::new();
    builder.argument("doom").unwrap();
    builder.capability("compositor", 0).unwrap();
    builder.variable("USER", "a=b").unwrap();
    builder.argument("").unwrap();
    builder.capability("memory", 127).unwrap();
    builder.variable("USERS", "").unwrap();
    // Not to be confused with the other one.
    builder.file("memory", 5).unwrap();
    let mut bytes = [0; SIZE];
    bytes[..builder.bytes().len()].copy_from_slice(builder.bytes());

    let page = Page::new(&bytes);
    assert_eq!(texts(page.arguments()), ["doom", ""]);
    assert_eq!(texts(page.environment()), ["USER=a=b", "USERS="]);
    assert_eq!(page.variable("USER"), Some("a=b"));
    assert_eq!(page.variable("USERS"), Some(""));
    assert_eq!(page.variable("USE"), None);
    assert_eq!(page.capability("memory"), Some(127));
    assert_eq!(page.capability("compositor"), Some(0));
    assert_eq!(page.capability("screen"), None);
    assert_eq!(page.file("memory"), Some(5));
    assert_eq!(page.file("compositor"), None);
}

#[test]
fn an_empty_page_has_nothing() {
    for bytes in [&[][..], &[0; SIZE]] {
        let page = Page::new(bytes);
        assert_eq!(page.arguments().count(), 0);
        assert_eq!(page.capability(""), None);
    }
}

#[test]
fn a_full_page_stays_whole() {
    let mut builder = Builder::new();
    let text: String = "x".repeat(1000);
    for _ in 0..4 {
        builder.argument(&text).unwrap();
    }
    assert_eq!(builder.argument(&text), Err(Full));
    assert_eq!(builder.argument("a\0b"), Err(Full));
    builder.argument("fits").unwrap();
    let page = Page::new(builder.bytes());
    assert_eq!(page.arguments().count(), 5);
    assert!(builder.bytes().len() < SIZE);
}

#[test]
fn variables_change() {
    let mut environment = Environment::new();
    environment.set("A", "1").unwrap();
    environment.set("AB", "2").unwrap();
    environment.set("A", "three").unwrap();
    assert_eq!(environment.get("A"), Some("three"));
    let all: Vec<_> = environment.iter().collect();
    assert_eq!(all, [("AB", "2"), ("A", "three")]);
    environment.remove("AB");
    environment.remove("nothing");
    assert_eq!(environment.iter().count(), 1);

    let long = "x".repeat(2000);
    environment.set("A", &long).unwrap();
    assert_eq!(environment.set("B", &long), Err(Full));
    assert_eq!(environment.set("A", &"x".repeat(3000)), Err(Full));
    assert_eq!(environment.get("A"), Some(&long[..]));
    // Only its own old value makes room.
    environment.set("A", &long).unwrap();
}

#[test]
fn knows_names() {
    for name in ["A", "_", "a1_B"] {
        assert!(Environment::is_name(name));
    }
    for name in ["", "1a", "a b", "a=b", "ä"] {
        assert!(!Environment::is_name(name));
    }
}

#[test]
fn puts_values_into_text() {
    let mut environment = Environment::new();
    environment.set("NAME", "Minux").unwrap();
    environment.set("DOLLAR", "$NAME").unwrap();
    let mut room = [0; 20];
    for (text, expected) in [
        ("", ""),
        ("hi $NAME!", "hi Minux!"),
        ("$NAME$NAME", "MinuxMinux"),
        ("a$OTHER b", "a b"),
        ("$DOLLAR", "$NAME"),
        ("$ $5 $", "$ $5 $"),
        ("$NAME_", ""),
    ] {
        assert_eq!(environment.expand(text, &mut room), Ok(expected));
    }
    let long = "$NAME$NAME$NAME$NAME$NAME";
    assert_eq!(environment.expand(long, &mut room), Err(Full));
}

#[test]
fn reads_needs() {
    let needs = Needs::parse("# Doom\nwindow\n\n memory 4900 \nfile a.wad\nfile b\n").unwrap();
    assert!(needs.window && !needs.console);
    assert_eq!(needs.memory, 4900);
    assert_eq!(needs.files().collect::<Vec<_>>(), ["a.wad", "b"]);
    assert_eq!(needs.network, Network::Nothing);
    assert_eq!(needs.program, None);
    assert_eq!(Needs::parse("program box").unwrap().program, Some("box"));
    assert_eq!(Needs::parse("program"), Err(1));
    let network = |text| Needs::parse(text).map(|needs| needs.network);
    assert_eq!(network("network"), Ok(Network::Named));
    assert_eq!(network("network all"), Ok(Network::All));
    assert_eq!(network("network example.com"), Err(1));
    assert_eq!(Needs::parse("window\ndisk\n"), Err(2));
    assert_eq!(Needs::parse("memory many"), Err(1));
    assert_eq!(Needs::parse("file"), Err(1));
    assert_eq!(
        Needs::parse("file 1\nfile 2\nfile 3\nfile 4\nfile 5"),
        Err(5)
    );
}
