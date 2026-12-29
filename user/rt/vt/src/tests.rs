use crate::{BACKGROUND, Cell, Decoder, Key, Screen, TEXT};

type Small = Screen<10, 4>;

/// The text of all rows, with a bar after each, and what the screen answered.
fn show(screen: &mut Small, text: &str) -> (String, String) {
    let mut answers = String::new();
    screen.write(text.as_bytes(), &mut |a| {
        answers.push_str(str::from_utf8(a).unwrap());
    });
    (rows(screen), answers)
}

fn rows(screen: &Small) -> String {
    let (_, rows) = screen.size();
    let row = |row| {
        let text: String = screen.row(row).iter().map(|cell| cell.character).collect();
        text.trim_end().to_string() + "|"
    };
    (0..rows).map(row).collect()
}

#[track_caller]
fn check(text: &str, expected: &str, cursor: (usize, usize)) {
    let mut screen = Small::new();
    assert_eq!(show(&mut screen, text), (expected.into(), String::new()));
    assert_eq!(screen.cursor(), Some(cursor));
}

#[test]
fn plain_text() {
    check("one\ntwo", "one|two|||", (3, 1));
    check("one\r\ntwo\x08\x08x", "one|txo|||", (2, 1));
    check("a\tb", "a       b||||", (9, 0));
    check("1\n2\n3\n4\n5", "2|3|4|5|", (1, 3));
    // A full line leaves no empty one.
    check("0123456789", "0123456789||||", (9, 0));
    check("0123456789\nx", "0123456789|x|||", (1, 1));
    check("0123456789x", "0123456789|x|||", (1, 1));
    check("0123456789\r-", "-123456789||||", (1, 0));
}

#[test]
fn text_outside_ascii() {
    check(
        "h\u{e9}\u{20ac}\u{1f41f}!",
        "h\u{e9}\u{20ac}\u{1f41f}!||||",
        (5, 0),
    );
    let mut screen = Small::new();
    // Broken off, too long for what it is, and not a start.
    screen.write(b"\xc3x \xc0\x80 \x80", &mut |_| {});
    assert_eq!(rows(&screen), "x \u{fffd} \u{fffd}||||");
}

#[test]
fn moving() {
    check("\x1b[2;3Hx", "|  x|||", (3, 1));
    check("\x1b[99;99Hx", "|||         x|", (9, 3));
    check("\x1b[3Bx\x1b[2A\x1b[5Gy", "|    y||x|", (5, 1));
    check("abc\x1b[2Dx\x1b[Cy", "axcy||||", (4, 0));
    check("ab\x1b7\ncd\x1b8x", "abx|cd|||", (3, 0));
    check("a\x1b[4dx", "a||| x|", (2, 3));
}

#[test]
fn backwards_through_tabs() {
    check("\x1b[10Gx\x1b[Zy", "        yx||||", (9, 0));
    check("\x1b[9G\x1b[Zx", "x||||", (1, 0));
    check("\x1b[9G\x1b[5Zx", "x||||", (1, 0));
}

#[test]
fn again() {
    check("ab\x1b[3bc", "abbbbc||||", (6, 0));
    check("a\x1b[b", "aa||||", (2, 0));
    // It goes on in the next line.
    check("a\x1b[11b", "aaaaaaaaaa|aa|||", (2, 1));
}

#[test]
fn clearing() {
    let full = "aaaa\nbbbb\ncccc\x1b[2;3H";
    let after = |code: &str| {
        let mut screen = Small::new();
        show(&mut screen, &format!("{full}{code}")).0
    };
    assert_eq!(after("\x1b[J"), "aaaa|bb|||");
    assert_eq!(after("\x1b[1J"), "|   b|cccc||");
    assert_eq!(after("\x1b[2J"), "||||");
    assert_eq!(after("\x1b[K"), "aaaa|bb|cccc||");
    assert_eq!(after("\x1b[1K"), "aaaa|   b|cccc||");
    assert_eq!(after("\x1b[2X"), "aaaa|bb|cccc||");
    assert_eq!(after("\x1b[P"), "aaaa|bbb|cccc||");
    assert_eq!(after("\x1b[2@"), "aaaa|bb  bb|cccc||");
    assert_eq!(after("\x1b[L"), "aaaa||bbbb|cccc|");
    assert_eq!(after("\x1b[M"), "aaaa|cccc|||");
    assert_eq!(after("\x1b[99M"), "aaaa||||");
}

#[test]
fn some_rows_scroll() {
    check("a\nb\nc\nd\x1b[2;3r\x1b[3H\nx", "a|c|x|d|", (1, 2));
    check("a\nb\nc\nd\x1b[2;3r\x1b[2H\x1bMx", "a|x|b|d|", (1, 1));
    // The cursor stays inside, but it can start outside.
    check("\x1b[2;3r\x1b[2H\x1b[9Ax", "|x|||", (1, 1));
    check("\x1b[2;3r\x1b[4H\nx", "|||x|", (1, 3));
    check("a\nb\x1b[S", "b||||", (1, 1));
}

#[test]
fn colors() {
    let mut screen = Small::new();
    let text = "a\x1b[31mb\x1b[1mc\x1b[0;7md\x1b[38;2;1;2;3;48;5;196;4me\x1b[mf";
    show(&mut screen, text);
    let cell = |character, text, background, underline| Cell {
        character,
        text,
        background,
        underline,
    };
    let expected = [
        cell('a', TEXT, BACKGROUND, false),
        cell('b', 0xcc_40_40, BACKGROUND, false),
        cell('c', 0xff_60_60, BACKGROUND, false),
        cell('d', BACKGROUND, TEXT, false),
        cell('e', 0xff_00_00, 0x01_02_03, true),
        cell('f', TEXT, BACKGROUND, false),
    ];
    assert_eq!(screen.row(0)[..6], expected);
}

#[test]
fn the_second_screen() {
    let mut screen = Small::new();
    assert_eq!(show(&mut screen, "main\x1b[?1049h\x1b[Hx").0, "x||||");
    assert_eq!(show(&mut screen, "\x1b[?1049l!").0, "main!||||");
    // Leaving it twice does nothing.
    assert_eq!(show(&mut screen, "\x1b[?1047l?").0, "main!?||||");
}

#[test]
fn questions() {
    let mut screen = Small::new();
    assert_eq!(show(&mut screen, "ab\n\x1b[6n").1, "\x1b[2;1R");
    assert_eq!(show(&mut screen, "\x1b[5n\x1b[c").1, "\x1b[0n\x1b[?62;22c");
}

#[test]
fn what_it_doesn_t_know_leaves_no_trace() {
    check("a\x1b]0;title\x07b\x1b]2;x\x1b\\c", "abc||||", (3, 0));
    check(
        "a\x1b(Bb\x1b[>4;1mc\x1b[?2004hd\x1b[2 qe",
        "abcde||||",
        (5, 0),
    );
    check("a\x1b[31\x18b", "ab||||", (2, 0));
}

#[test]
fn a_smaller_part() {
    let mut screen = Small::new();
    screen.set_size(4, 2);
    assert_eq!(show(&mut screen, "abcdef\nx").0, "ef|x|");
    let mut changed = |row| screen.take_changed(row);
    assert_eq!([changed(0), changed(0), changed(1)], [true, false, true]);
}

/// Nothing a program writes may crash the terminal.
#[test]
fn any_bytes() {
    let mut random = 1_u64;
    let mut next = || {
        random = random
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        random >> 33
    };
    // Mostly from what codes are made of.
    let likely = b"\x1b\x1b\x1b[[[[?;;0123456789ABCDEFGHJKLMPSTX@dhlmnrsu78cM\n\r\t\x08ab";
    let mut screen = Small::new();
    for i in 0..300_000 {
        let byte = match next() % 8 {
            0 => next() as u8,
            _ => likely[next() as usize % likely.len()],
        };
        if i % 1000 == 0 {
            screen.set_size(next() as usize % 12, next() as usize % 6);
        }
        screen.write(&[byte], &mut |_| {});
        let ((columns, rows), cursor) = (screen.size(), screen.cursor().unwrap_or((0, 0)));
        assert!(cursor.0 < columns && cursor.1 < rows);
    }
}

fn decode(decoder: &mut Decoder, bytes: &[u8]) -> Vec<Key> {
    bytes.iter().filter_map(|b| decoder.push(*b)).collect()
}

#[test]
fn keys_there_and_back() {
    let special = [
        Key::UP,
        Key::DOWN,
        Key::LEFT,
        Key::RIGHT,
        Key::HOME,
        Key::END,
        Key::DELETE,
    ];
    for application in [false, true] {
        let characters = (0..0x7f).filter(|c| *c != 0x1b && *c != 0x0d).map(Key);
        for key in characters.chain(special) {
            let mut decoder = Decoder::default();
            let encoded = key.encode(application);
            assert_eq!(decode(&mut decoder, encoded.bytes()), [key]);
            assert_eq!(decoder, Decoder::default());
        }
    }
    assert_eq!(Key::CLOSE.encode(false).bytes(), b"");
}

#[test]
fn escape_alone_or_not() {
    let mut decoder = Decoder::default();
    assert_eq!(decode(&mut decoder, b"\x1b"), []);
    assert!(decoder.is_unsure());
    assert_eq!(decoder.give_up(), Some(Key::ESCAPE));
    assert_eq!(decoder.give_up(), None);
    assert_eq!(decode(&mut decoder, b"\x1b\x1b[A"), [Key::ESCAPE, Key::UP]);
    // With control, F5, and a character that isn't ASCII.
    let keys = decode(&mut decoder, b"\x1b[1;5C\x1b[15~\xc3\xa9x");
    assert_eq!(keys, [Key::RIGHT, Key(b'x'.into())]);
}
