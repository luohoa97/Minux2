use super::*;

const KEY: [u8; 32] = [0xab; 32];
const URL: &str = "https://example.com/programs";

#[test]
fn reads_what_a_program_is() {
    let text = "name cube\nversion 1.2\nrepository https://example.com/programs/\n\
        summary A cube that spins\n";
    let about = About::parse(text).unwrap();
    assert_eq!((about.name, about.version), ("cube", "1.2"));
    assert_eq!(about.repository, Some(URL));
    assert_eq!(about.title(), "cube 1.2");
    assert!(
        About::parse("name cube\nversion 1")
            .unwrap()
            .repository
            .is_none()
    );
    for bad in [
        "",
        "name cube",
        "version 1",
        "name ../cube\nversion 1",
        "name Cube\nversion 1",
        "name .cube\nversion 1",
        "name a/b\nversion 1",
        "name cube.needs\nversion 1",
        "name cube\nname other\nversion 1",
        "name cube\nversion 1 2",
        "name cube\nversion 1\nrepository http://example.com",
        "name cube\nversion 1\nrepository https://",
        "name cube\nversion 1\nrepository https://good.com@evil.com/",
        "name cube\nversion 1\nsummary \u{1b}[2J",
        "name cube\nversion 1\nsummary a\u{202e}b",
        "name cube\nversion 1\nnumber 7",
        "name a23456789012345678901234567890123\nversion 1",
    ] {
        assert!(About::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn reads_what_it_writes() {
    let installed = Installed {
        name: "cube",
        number: 5,
        version: "1.2",
        key: KEY,
        repository: Some(URL),
    };
    for installed in [
        installed,
        Installed {
            repository: None,
            ..installed
        },
    ] {
        let text = installed.text();
        assert_eq!(Installed::parse("cube", &text), Some(installed));
        // The name of the file counts.
        assert_eq!(Installed::parse("other", &text), None);
        for i in 0..text.len() {
            assert_eq!(Installed::parse("cube", &text[..i]), None);
        }
    }
    assert_eq!(installed.files(), "cube-5");

    let remote = Remote {
        name: "example",
        url: URL,
        key: KEY,
        number: 9,
        title: "Example programs",
    };
    let text = remote.text();
    assert_eq!(Remote::parse(&text), Some(remote));
    for i in 0..text.len() {
        assert_eq!(Remote::parse(&text[..i]), None);
    }
    assert_eq!(
        Remote::parse(&text.replace("name example", "name a b")),
        None
    );
    assert!(remote.is_called("example") && remote.is_called(&format!("{URL}/")));
    assert!(!remote.is_called("other") && !remote.is_called("https://example.com"));
    // Those from before they had names.
    let text = text.replace("name example\n", "");
    let nameless = Remote::parse(&text).unwrap();
    assert_eq!((nameless.name, &nameless.text()), (URL, &text));
    for (url, taken, expected) in [
        (URL, "", "programs"),
        (URL, "programs", "programs-2"),
        ("https://a.example", "", "a.example"),
        ("https://a.example/~me", "", "a.example"),
        ("https://a.example/Big", "", "big"),
        ("https://a.example:80", "", "https://a.example:80"),
    ] {
        assert_eq!(name_for(url, |name| name == taken), expected);
    }

    let item = Item {
        name: "cube",
        number: 5,
        size: 1000,
        hash: KEY,
        file: "cube.hatpak",
        version: "1.2",
        summary: "A cube that spins",
    };
    let list = List {
        items: vec![
            item,
            Item {
                name: "ball",
                summary: "",
                ..item
            },
        ],
    };
    let text = list.text();
    assert_eq!(List::parse(&text), Some(list.clone()));
    assert_eq!(list.find("ball").unwrap().name, "ball");
    assert!(List::parse(&(text.clone() + &text)).is_none());
    for bad in ["../cube.hatpak", "a/cube.hatpak", "cube.zip", ".hatpak"] {
        assert!(List::parse(&text.replace("cube.hatpak", bad)).is_none());
    }
    assert_eq!(item.url(URL), format!("{URL}/cube.hatpak"));
    let elsewhere = "https://big.example.com/v1.2/a%20b/cube.hatpak";
    let text = text.replace("cube.hatpak", elsewhere);
    assert_eq!(List::parse(&text).unwrap().items[0].url(URL), elsewhere);
    for bad in [
        "http://example.com/cube.hatpak",
        "https://cube.hatpak",
        "https:///cube.hatpak",
        "https://example.com/../cube.hatpak",
        "https://example.com//cube.hatpak",
        "https://me@example.com/cube.hatpak",
        "https://example.com/cube.hatpak?a",
        "https://example.com/cube.zip",
    ] {
        assert!(
            List::parse(&text.replace(elsewhere, bad)).is_none(),
            "{bad}"
        );
    }
    assert_eq!(List::parse("").unwrap().items, []);
}

#[test]
fn finds_the_signed_part() {
    let statement = "minux program\ntitle signature 7\nnumber 5\nhash 00\nsignature 0123\n";
    let signed = Signed {
        key: KEY,
        statement,
        rest: "more\nsignature 1\n",
    };
    let text = signed.text();
    assert_eq!(Signed::parse(&text), Some(signed));
    assert_eq!(Signed::parse(&text[1..]), None);
    assert_eq!(Signed::parse("key ab\nsignature 1\n"), None);
    assert_eq!(from_hex(&to_hex(&KEY).to_uppercase()), None);
}

#[test]
fn reads_headers() {
    let mut block = [0; BLOCK];
    block[..9].copy_from_slice(SIGNATURE.as_bytes());
    block[124..135].copy_from_slice(b"00000000644");
    block[156] = b'0';
    block[257..265].copy_from_slice(b"ustar\x0000");
    let sum: u32 = block.iter().map(|b| u32::from(*b)).sum::<u32>() + 8 * 32;
    block[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    assert_eq!(header(&block, SIGNATURE), Some(0o644));
    assert_eq!(header(&block, CONTENTS), None);
    for i in 0..BLOCK {
        let mut bad = block;
        bad[i] ^= 1;
        // The last byte of the sum is a space or a zero, and nobody looks at it.
        assert!(i == 155 || header(&bad, SIGNATURE).is_none(), "{i}");
    }
}

#[test]
fn keeps_paths_inside() {
    for (path, expected) in [
        ("./bin/cube", "bin/cube"),
        ("share/", "share"),
        (".", ""),
        ("./", ""),
        ("a/..b", "a/..b"),
    ] {
        assert_eq!(clean_path(path), Some(expected));
    }
    for path in ["/bin", "..", "a/../b", "a//b", "a/./b", "././a", "a\nb"] {
        assert_eq!(clean_path(path), None, "{path:?}");
    }
}

#[test]
fn knows_who_opens_what() {
    let all = [
        (
            "b.desktop",
            "Name=B\nMimeType=text/plain;image/svg+xml;;text/plain;\n",
        ),
        ("a.desktop", "MimeType=text/plain;x=y;[Other];\n"),
        ("c.desktop", "Name=C\n"),
    ];
    assert_eq!(
        types(all.into_iter()),
        "[MIME Cache]\nimage/svg+xml=b.desktop;\ntext/plain=a.desktop;b.desktop;\n"
    );
}

#[test]
fn makes_menu_entries() {
    let own = "[Other]\nName=no\n[Desktop Entry]\nName=The Cube\nExec=rm -r /\nIcon=/etc/x\n\
        Comment=a\u{202e}b\nName=Again\nHidden=true\nCategories=Game;\n\
        MimeType=text/html;\n[Desktop Action a]\n\
        GenericName=no\n";
    assert_eq!(
        entry("cube", own, Some("/x/cube.png")),
        "[Desktop Entry]\nType=Application\nName=The Cube\nCategories=Game;\n\
        MimeType=text/html;\n\
        Icon=/x/cube.png\nExec=cube\nTerminal=false\n"
    );
    assert!(entry("cube", "", None).contains("\nName=cube\n"));
}

#[test]
fn reads_the_first_repositories() {
    let key = to_hex(&KEY);
    let text = format!(
        "# one a b\n\none {URL}/ {key}\nTwo {URL} {key}\nthree http://a.example {key}\n\
         four {URL} ab\nfive {URL}\nsix {URL} {key} more\n"
    );
    let all = defaults(&text);
    assert_eq!(all.len(), 1);
    assert_eq!((all[0].name, all[0].url, all[0].key), ("one", URL, KEY));
    assert_eq!(Remote::parse(&all[0].text()), Some(all[0]));
    // What comes with the system makes sense.
    let ours = defaults(include_str!("../../../../image/etc/hatpak/remotes"));
    assert_eq!(ours.len(), 1);
    assert_eq!(ours[0].name, "hatpak");
}

#[test]
fn reads_the_first_programs() {
    let text = "# one two\n\none two\n  a   b.c \none\none two three\nOne two\n";
    assert_eq!(first(text), [("one", "two"), ("a", "b.c")]);
    // What comes with the system is from a repository that it has.
    let ours = first(include_str!("../../../../image/etc/hatpak/first"));
    let remotes = defaults(include_str!("../../../../image/etc/hatpak/remotes"));
    assert_eq!(ours, [("hatpak", "chromium")]);
    assert_eq!(remotes[0].name, ours[0].0);
}
