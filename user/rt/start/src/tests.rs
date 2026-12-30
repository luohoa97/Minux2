extern crate std;

use crate::{Builder, Environment, Full, Needs, Network, Page, Path, SIZE, Unclear, Want, Words};
use std::{format, string::String, string::ToString, vec::Vec};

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
fn splits_words() {
    let mut environment = Environment::new();
    environment.set("NAME", "Minux").unwrap();
    environment.set("TRICKY", "a 'b $NAME").unwrap();
    environment.set("EMPTY", "").unwrap();
    environment.set("HOME", "/var/home/me").unwrap();
    let mut room = [0; 40];
    for (text, expected) in [
        ("", &[][..]),
        ("  \t ", &[]),
        (" a  bc ", &["a", "bc"]),
        ("hi $NAME!", &["hi", "Minux!"]),
        ("$NAME$NAME", &["MinuxMinux"]),
        ("$TRICKY", &["a 'b $NAME"]),
        ("a$OTHER $OTHER $EMPTY b", &["a", "b"]),
        ("\"$OTHER\" '' \"\"", &["", "", ""]),
        ("$ $5 $", &["$", "$5", "$"]),
        ("$NAME_", &[]),
        ("A='hi  you'", &["A=hi  you"]),
        ("'$NAME \\\"'\"$NAME '\"x", &["$NAME \\\"Minux 'x"]),
        (r#"a\ b \$NAME \\ \"#, &["a b", "$NAME", "\\", "\\"]),
        (r#""\$NAME \" \\ \n""#, &[r#"$NAME " \ \n"#]),
        (
            "~ ~/a ~b a~",
            &["/var/home/me", "/var/home/me/a", "~b", "a~"],
        ),
        ("'~' \\~ \"~\"", &["~", "~", "~"]),
        ("ä\\ö", &["äö"]),
    ] {
        let words = Words::split(text, &environment, &mut room).unwrap();
        assert_eq!(words.iter().collect::<Vec<_>>(), expected, "{text}");
    }
    for text in ["'", "a \"b", "\"'\"'", "\"\\\""] {
        let words = Words::split(text, &environment, &mut room);
        assert_eq!(words, Err(Unclear::Quote), "{text}");
    }
    let long = "x".repeat(40);
    let words = Words::split(&long, &environment, &mut room);
    assert_eq!(words, Err(Unclear::TooLong));
    // Without a home, it's an ordinary character.
    let words = Words::split("~", &Environment::new(), &mut room).unwrap();
    assert_eq!(words.iter().collect::<Vec<_>>(), ["~"]);
}

#[test]
fn follows_paths() {
    let start = Path::TOP.join("var/home").unwrap();
    for (path, expected) in [
        ("", "/var/home"),
        (".", "/var/home"),
        ("me//", "/var/home/me"),
        ("..", "/var"),
        ("../..", "/"),
        ("../../../..", "/"),
        ("../tmp/./a", "/var/tmp/a"),
        ("/", "/"),
        ("/usr/../etc/", "/etc"),
    ] {
        assert_eq!(start.join(path).unwrap().as_str(), expected);
    }
    assert!(start.join(&"x".repeat(300)).is_err());

    assert_eq!(start.inside("/var"), Some("home"));
    assert_eq!(start.inside("/var/home"), Some(""));
    assert_eq!(start.inside("/"), Some("var/home"));
    assert_eq!(start.inside("/va"), None);
    assert_eq!(start.inside("/var/home/me"), None);
    assert_eq!(Path::TOP.inside("/"), Some(""));
}

#[test]
fn reads_needs() {
    let needs = Needs::parse("# Doom\nwindow\n\n memory 4900 \n").unwrap();
    assert!(needs.window && !needs.console);
    assert_eq!(needs.memory, Some(4900));
    assert_eq!(needs.network, Network::Nothing);
    assert_eq!(needs.program, None);
    assert_eq!(Needs::parse("program box").unwrap().program, Some("box"));
    assert_eq!(Needs::parse("program"), Err(1));
    assert!(Needs::parse("directory").unwrap().directory);
    let network = |text| Needs::parse(text).map(|needs| needs.network);
    assert_eq!(network("network"), Ok(Network::Named));
    assert_eq!(network("network www"), Ok(Network::NamedWithWww));
    assert_eq!(network("network internet"), Ok(Network::Internet));
    assert_eq!(network("network all"), Ok(Network::All));
    assert_eq!(network("network example.com"), Err(1));
    assert!(!needs.sound && Needs::parse("sound").unwrap().sound);
    assert!(!needs.picker && Needs::parse("picker").unwrap().picker);
    assert!(!Needs::parse("picker").unwrap().picker_only_reads);
    let reads = Needs::parse("picker read").unwrap();
    assert!(reads.picker && reads.picker_only_reads);
    assert!(!reads.picker_for_paths);
    let paths = Needs::parse("picker paths").unwrap();
    assert!(paths.picker && paths.picker_for_paths && !paths.picker_only_reads);
    assert!(paths.for_download().picker_for_paths);
    assert_eq!(Needs::parse("picker all"), Err(1));
    assert!(!needs.gpu && Needs::parse("gpu").unwrap().gpu);
    assert_eq!(Needs::parse("gpu all"), Err(1));
    assert!(!needs.launcher && Needs::parse("launcher").unwrap().launcher);
    assert!(!needs.terminal && Needs::parse("terminal").unwrap().terminal);
    assert!(!needs.shell && Needs::parse("shell").unwrap().shell);
    let bus = Needs::parse("bus own org.example.A\nbus talk org.example.*\nbus hear org.example.B")
        .unwrap();
    let names: Vec<_> = bus.names_on_bus().collect();
    assert!(!needs.bus && bus.bus);
    assert_eq!(
        names,
        [
            "own org.example.A",
            "talk org.example.*",
            "hear org.example.B"
        ]
    );
    for wrong in ["bus", "bus own", "bus own name", "bus see org.example.A"] {
        assert_eq!(Needs::parse(wrong), Err(1));
    }
    assert_eq!(needs.commands().count(), 0);
    let needs = Needs::parse("commands ls cat").unwrap();
    assert_eq!(needs.commands().collect::<Vec<_>>(), ["ls", "cat"]);
    let needs = Needs::parse("directory /usr/share/doom read\ndirectory ~/.doom").unwrap();
    let only: Vec<_> = needs
        .only()
        .map(|only| (only.path, only.only_read))
        .collect();
    assert_eq!(only, [("/usr/share/doom", true), ("~/.doom", false)]);
    assert_eq!(Needs::parse("directory doom"), Err(1));
    assert_eq!(Needs::parse("commands"), Err(1));
    assert_eq!(Needs::parse("window\ndisk\n"), Err(2));
    assert_eq!(Needs::parse("memory many"), Err(1));
    assert_eq!(Needs::parse("file a"), Err(1));
}

/// What toybox really asks for, for a command line without quotes.
fn files(line: &str) -> String {
    files_of(include_str!("../../../toybox/toybox.needs"), line)
}

fn files_of(needs: &str, line: &str) -> String {
    let needs = Needs::parse(needs).unwrap();
    let words: Vec<_> = line.split(' ').collect();
    let mut files = Vec::new();
    needs.files_in(&words, |file, mode| files.push(format!("{file} {mode:?}")));
    files.join(", ")
}

#[test]
fn finds_files_in_arguments() {
    for (line, expected) in [
        ("cat file.txt", "file.txt Read"),
        ("/usr/bin/cat -n a - b", "a Read, b Read"),
        ("cat", ""),
        ("cat -- -v", "-v Read"),
        ("toybox cat a", "a Read"),
        ("toybox", ""),
        ("nothing a", ""),
        ("echo a", ""),
        ("printf a b", ""),
        ("seq 3", ""),
        ("ls", ". Read"),
        ("ls -la", ". Read"),
        ("ls --color=auto -w 80 b", "b Read"),
        ("head -n 5 a", "a Read"),
        ("head -qn5 a", "a Read"),
        ("head --lines 5 a", "a Read"),
        ("tail -5 a", "a Read"),
        ("grep x", ""),
        ("grep -r x", ". Read"),
        ("grep -r x a", "a Read"),
        ("grep x a b", "a Read, b Read"),
        ("grep -e x a", "a Read"),
        ("grep -ie x a", "a Read"),
        ("grep -f list a", "list Read, a Read"),
        ("grep -A 3 x a", "a Read"),
        ("sed s/a/b/ a", "a Read"),
        ("sed -i s/a/b/ a b", "a Folder, b Folder"),
        ("sed -i.old -e s/a/b/ a", "a Folder"),
        ("sed -n -f script a", "script Read, a Read"),
        ("cp a b", "a Read, b Write"),
        ("cp -r a b c", "a Read, b Read, c Into"),
        ("cp -pat c a b", "c Write, a Read, b Read"),
        ("cp -t c a b", "c Write, a Read, b Read"),
        ("cp -F a b", "a Read, b Into"),
        ("mv a b", "a Folder, b Into"),
        ("mv a b c", "a Folder, b Folder, c Into"),
        ("rm -rf a b", "a Folder, b Folder"),
        ("chmod 755 a b", "a Write, b Write"),
        ("chmod -R u+x,g-w a", "a Write"),
        ("chmod -x a", "a Write"),
        ("chmod -R -rw a b", "a Write, b Write"),
        ("mkdir -p a/b", "a/b Make"),
        ("mkdir -m 700 a", "a Make"),
        ("touch -d 2026-01-01 a", "a Write"),
        ("touch -r a b", "a Read, b Write"),
        ("tee -a a", "a Write"),
        ("sort -k 2 -o a b", "a Write, b Read"),
        ("uniq a b", "a Read, b Write"),
        ("cmp a b 10 20", "a Read, b Read"),
        ("find", ". Read"),
        ("find -name a", ". Read"),
        ("find -L a b -name c -newer d", "a Read, b Read, d Read"),
        ("find a -type f -delete", "a Write"),
        ("md5sum a", "a Read"),
        ("md5sum -c a", "a Read, . Read"),
        ("split a", "a Read, x Folder"),
        ("split -l 2 a b", "a Read, b Folder"),
        ("find -delete", ". Write"),
        ("test -f a", "-f Read, a Read"),
    ] {
        assert_eq!(files(line), expected, "{line}");
    }
    for wrong in [
        "arguments cat",
        "arguments cat:",
        "arguments : read",
        "arguments cat: reads",
        "arguments cat: -",
        "arguments cat: -n!read",
        "arguments cat: last",
        "arguments cat: textual",
    ] {
        assert_eq!(Needs::parse(wrong), Err(1), "{wrong}");
    }
}

#[test]
fn finds_archives_in_arguments() {
    let tar = include_str!("../../../bsdtar/bsdtar.needs");
    let unzip = include_str!("../../../bsdunzip/bsdunzip.needs");
    for (line, expected) in [
        ("tar xf a", "a Read, . Write"),
        ("tar -xf a", "a Read, . Write"),
        ("tar -xvzfa b", "a Read, . Write"),
        ("tar xzfC a b c", "a Read, b Into"),
        ("tar xf a -C b", "a Read, b Into"),
        ("tar -x --file=a --directory b", "a Read, b Into"),
        ("tar xOf a b", "a Read"),
        ("tar x", ". Write"),
        ("tar tf a b", "a Read"),
        ("tar -tvf a", "a Read"),
        // The letters of a value aren't options.
        ("tar -tfx", "x Read"),
        ("tar cf a b c", "a Write, b Read, c Read"),
        ("tar -czvf a b", "a Write, b Read"),
        ("tar cf a --exclude b c", "a Write, c Read"),
        ("tar cf - b", "b Read"),
        ("tar cf a -C b c", "a Write, b Read"),
        ("tar rf a b", "a Write, b Read"),
        ("tar", ""),
        ("tar --help", ""),
        ("unzip a", "a Read, . Write"),
        ("/usr/bin/unzip -oq a b -x c d", "a Read, . Write"),
        ("unzip a -d b", "a Read, b Into"),
        ("unzip -db a", "b Into, a Read"),
        ("unzip -l a", "a Read"),
        ("unzip -Z1 a", "a Read"),
        ("unzip -p a b", "a Read"),
        ("unzip a -t", "a Read"),
    ] {
        let needs = if line.contains("unzip") { unzip } else { tar };
        assert_eq!(files_of(needs, line), expected, "{line}");
    }
    assert_eq!(Needs::parse("arguments tar: current"), Err(1));
}

#[test]
fn finds_directories_for_tree() {
    let needs = include_str!("../../../tree/tree.needs");
    for (line, expected) in [
        ("tree", ". Read"),
        ("tree a b", "a Read, b Read"),
        ("tree -a -L 2", ". Read"),
        ("tree -aL2 a", "a Read"),
        ("tree -I a -P b --sort size", ". Read"),
        ("tree --sort=size --dirsfirst a", "a Read"),
        ("tree -o a b", "a Write, b Read"),
        ("tree --gitfile a", "a Read, . Read"),
        ("tree -- -a", "-a Read"),
    ] {
        assert_eq!(files_of(needs, line), expected, "{line}");
    }
}

#[test]
fn limits_downloads() {
    let all = "window\nservices\nprograms\nprocesses end\nend\nrestart\nstop\npower\naccounts\nlog-out\nsystem\nhatpaks\npermissions\nlauncher\ngpu\nsound\n\
        terminal\nshell\nbus own org.minux.A\npicker\nnetwork internet\ndirectory\narguments cat: read\ndirectory ~/Documents\n\
        file ~/.config/list\ndirectory /etc\ndirectory ~/Pictures/Two words\ndirectory ~/Music  read\ndirectory /usr/share/fonts\n\
        directory /usr/share/../../var\ndirectory /usr/shared";
    let needs = Needs::parse(all).unwrap().for_download();
    assert!(needs.window && needs.console && needs.sound && needs.picker);
    assert!(!needs.services && !needs.programs && !needs.end && !needs.restart);
    assert!(!needs.stop);
    assert!(!needs.processes && !needs.ends_processes);
    assert!(
        !needs.power
            && !needs.accounts
            && !needs.system
            && !needs.hatpaks
            && !needs.log_out
            && !needs.permissions
            && !needs.confirm
            && !needs.launcher
            && !needs.directory
    );
    assert!(!needs.terminal && !needs.shell && !needs.bus);
    assert_eq!(needs.names_on_bus().count(), 0);
    assert_eq!(needs.files().count(), 0);
    let wants: Vec<_> = needs.wants().map(|want| want.to_string()).collect();
    let expected = [
        "network internet",
        "gpu",
        "directory ~/Documents",
        "directory ~/Pictures/Two words",
        "directory ~/Music read",
    ];
    assert_eq!(wants, expected);
    needs.files_in(&["cat", "file"], |name, _| panic!("got {name}"));
    let less = needs.without_wants();
    assert_eq!(less.wants().count(), 0);
    // Everybody can read those.
    assert!(less.only().map(|only| only.path).eq(["/usr/share/fonts"]));
    assert!(less.window && less.network == Network::Nothing);

    // What it asks for reads the same again.
    let again = wants.join("\n");
    let again = Needs::parse(&again).unwrap().for_download();
    assert!(again.wants().eq(needs.wants()));
}

#[test]
fn names_single_files() {
    let needs = Needs::parse("window\nfile ~/.config/list\n  file ~/a b").unwrap();
    assert!(needs.files().eq([".config/list", "a b"]));
    assert_eq!(needs.only().count(), 0);
    for path in [
        "",
        "/etc/list",
        "~",
        "~/",
        "~/a/../b",
        "~/a//b",
        "~/a/",
        "list",
    ] {
        assert_eq!(
            Needs::parse(&format!("file {path}")).err(),
            Some(1),
            "{path:?}"
        );
    }
}

#[test]
fn hides_no_directory() {
    for path in [
        "",
        "/",
        ".config/fish",
        "a/.b",
        "..",
        "a/../b",
        "a//b",
        "a/",
        "Programs",
        "Programs/other-1234",
        ".local/programs",
        ".local/programs/other-1234",
        "a\u{202e}b",
        "a\tb",
        "Documents                 (only to look)",
        "a /b",
        "this/is/a/path/that/is/much/too/long/to/read/in/a/window",
    ] {
        let text = format!("directory ~/{path}");
        // Some of these aren't lines at all.
        if let Ok(needs) = Needs::parse(&text) {
            assert_eq!(needs.for_download().wants().count(), 0, "{path:?}");
        }
    }
    let home = Needs::parse("directory ~").unwrap().for_download();
    assert!(home.wants().eq([Want::Directory {
        path: "",
        only_read: false
    }]));
    assert_eq!(home.wants().next().unwrap().to_string(), "directory ~");
    let needs = Needs::parse("network all").unwrap().for_download();
    assert_eq!(needs.wants().count(), 0);
}

/// Their arguments are patterns, even if there's a file with that name.
#[test]
fn finds_no_files_in_patterns() {
    let pgrep = include_str!("../../../procps/pgrep.needs");
    let pkill = include_str!("../../../procps/pkill.needs");
    for (line, expected) in [
        ("pkill yes", ""),
        ("pkill -9 -f sleep", ""),
        ("pkill -u me -x yes", ""),
        ("pkill -F a", "a Read"),
        ("pkill --pidfile=a yes", "a Read"),
        ("pgrep -a yes", ""),
        ("pgrep -d , -F a", "a Read"),
    ] {
        let needs = if line.contains("pkill") { pkill } else { pgrep };
        assert_eq!(files_of(needs, line), expected, "{line}");
    }
    let (pgrep, pkill) = (Needs::parse(pgrep).unwrap(), Needs::parse(pkill).unwrap());
    assert!(pgrep.processes && !pgrep.ends_processes && !pgrep.end);
    assert!(pkill.processes && pkill.ends_processes);
}
