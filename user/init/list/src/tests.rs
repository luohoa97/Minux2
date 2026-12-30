extern crate std;

use super::*;
use abi::rights;
use std::{boxed::Box, format, string::String};

const LIST: &str = "\
# A small one.
service names
program names
frames 64
keep answering

service ps2
program keyboard
argument 1
frames 64
use compositor weston
ports 0x60 0x60
interrupt 1
memory 4
keep running

service weston
program weston
argument caller ps2 panel
frames 100
endpoint
keep answering

service panel
program weston-panel
frames 200
urgency high
use compositor weston
use files files
env PROMPT a> \n\
env EMPTY \n\
shares
takes-users-along
directory /usr read
user
directory /var/home read
directory ~/.panel write
opener shell
log
keep running

service files
program files
frames 64
virtio 2 1
keep answering-slowly

service shell
program shell
frames 64
keep when-asked
";

fn read(text: &str) -> Result<&'static [Service<'static>], Problem> {
    let text = Box::leak(Box::<str>::from(text));
    parse(text, Box::leak(Box::new(Storage::new())))
}

#[test]
fn a_list_has_what_the_file_says() {
    let list = read(LIST).unwrap();
    assert_eq!(list.len(), 6);
    assert_eq!(list[1].argument, 1);
    assert_eq!(list[1].urgency, abi::urgency::NORMAL);
    assert_eq!(
        list[1].extras,
        [
            Extra::Ports(0x60, 0x60),
            Extra::Interrupt(1),
            Extra::Memory(4)
        ]
    );
    assert_eq!(list[2].argument, client_badge(1) | client_badge(3) << 32);
    assert_eq!(
        list[3],
        Service {
            name: "panel",
            file: &[],
            loaded: Some("weston-panel"),
            argument: 0,
            frames: 200,
            urgency: abi::urgency::HIGH,
            uses: &[
                Use {
                    role: "compositor",
                    provider: "weston"
                },
                Use {
                    role: "files",
                    provider: "files"
                },
            ],
            shares: true,
            environment: &[("PROMPT", "a> "), ("EMPTY", ""),],
            extras: &[
                Extra::Directory("/usr", rights::READ),
                Extra::Directory("/var/home", rights::READ),
                Extra::Directory("~/.panel", rights::READ | rights::WRITE),
                Extra::Opener(&["shell"]),
                Extra::Log,
            ],
            keep: Keep::Running,
            takes_users_along: true,
            when: When::LoggedIn,
            forgets: false,
        }
    );
    // Nothing comes from the services around it.
    assert_eq!(
        (list[5].uses.len(), list[5].extras.len(), list[5].shares),
        (0, 0, false)
    );
}

/// Otherwise a mistake in there only shows when it boots.
#[test]
fn reads_the_desktops() {
    for list in [
        include_str!("../../weston.services"),
        include_str!("../../../../xtask/services/lxqt"),
    ] {
        assert_eq!(read(list).err(), None);
    }
}

#[test]
fn paths_in_the_home() {
    assert_eq!(in_home("~/.panel"), Some("/.panel"));
    assert_eq!(in_home("~"), Some(""));
    assert_eq!(in_home("~me"), None);
    assert_eq!(in_home("/usr/~"), None);
    // Only for services that work for someone.
    fails("user\n", "", 24);
    fails("user\n", "login-screen\n", 24);
    fails("user\n", "user\nlogin-screen\n", 36);
}

#[test]
fn users_log_in() {
    let list = |more: &str| LIST.replace("log\n", more);
    let all = "log-in\naccounts\nforgets\nuse accounts files\n";
    let list_with = read(&list(all)).unwrap();
    assert!(list_with[3].forgets);
    assert!(
        list_with[3]
            .extras
            .ends_with(&[Extra::LogIn, Extra::Accounts])
    );
    assert!(read(&list("log-in\n")).is_err());
    assert!(read(&list("accounts\n")).is_err());
    assert!(read(&list("confirm\n")).is_err());
    assert!(read(&list("confirm\nuse accounts files\n")).is_ok());
    assert!(read(&list("log-out\n")).is_err());
    assert!(read(&list("log-out\nuse accounts files\n")).is_ok());
    // Whoever says that somebody is there can't wait for that.
    assert!(read(&list("sessions\n")).is_err());
    let sessions = |count: usize| {
        let mut text = LIST.replace("virtio 2 1", "sessions");
        text = text.replacen("program shell", "program shell\nsessions", count);
        read(&text)
    };
    assert!(sessions(0).is_ok());
    assert!(sessions(1).is_err());
}

#[test]
fn one_service_can_have_the_encrypted_home() {
    // It needs the service for accounts, and has to wait for a login.
    let alone = LIST.replace("virtio 2 1", "home-key");
    assert!(read(&alone).is_err());
    let services = crate::Service {
        name: "home",
        file: &[],
        loaded: None,
        argument: 1,
        frames: 100,
        urgency: abi::urgency::NORMAL,
        uses: &[
            crate::Use {
                role: "accounts",
                provider: "accounts",
            },
            crate::Use {
                role: "files",
                provider: "files",
            },
        ],
        shares: false,
        environment: &[],
        extras: &[Extra::HomeKey],
        keep: Keep::Answering,
        takes_users_along: false,
        when: When::LoggedIn,
        forgets: false,
    };
    let plain = |name| crate::Service {
        name,
        uses: &[],
        extras: &[],
        when: When::Always,
        ..services
    };
    let all = |home| [plain("names"), plain("files"), plain("accounts"), home];
    assert_eq!(check(&all(services)), Ok(()));
    let early = crate::Service {
        when: When::Always,
        ..services
    };
    assert!(check(&all(early)).is_err());
    // The compositor draws the login screen, too.
    let both = crate::Service {
        extras: &[Extra::Directory("~/.config", rights::READ)],
        when: When::WithUser,
        ..services
    };
    assert_eq!(check(&all(both)), Ok(()));
    let [names, files, accounts, home] = all(services);
    let second = crate::Service {
        name: "home-2",
        ..services
    };
    assert!(check(&[names, files, accounts, home, second]).is_err());
}

#[test]
fn a_program_can_know_three_callers() {
    let text = LIST.replace("caller ps2 panel", "caller ps2 panel shell");
    let badges = [1, 3, 5].map(client_badge);
    let argument = badges[0] | badges[1] << 32 | badges[2] << 48;
    assert_eq!(read(&text).unwrap()[2].argument, argument);
    fails("caller ps2 panel", "caller ps2 panel shell files", 19);
}

/// Changes one line, and says which line has the problem then.
#[track_caller]
fn fails(line: &str, with: &str, at: usize) {
    assert_eq!(LIST.matches(line).count(), 1, "{line:?}");
    let text = LIST.replace(line, with);
    match read(&text) {
        Err(problem) => assert_eq!(problem.line, at, "{problem}"),
        Ok(_) => panic!("{with:?} was fine"),
    }
}

#[test]
fn mistakes_have_line_numbers() {
    fails("ports 0x60 0x60", "ports 0x60 0x60 1", 12);
    fails("ports 0x60 0x60", "ports 0x61 0x60", 12);
    fails("ports 0x60 0x60", "ports 0x60 0x10000", 12);
    fails("ports 0x60 0x60", "port 0x60", 12);
    fails("interrupt 1\n", "interrupt\n", 13);
    fails("interrupt 1\n", "interrupt -1\n", 13);
    fails("log\n", "log all\n", 39);
    fails("log\n", "Log\n", 39);
    fails("directory /usr read", "directory /usr", 34);
    fails("directory /usr read", "directory /usr all", 34);
    fails("directory /usr read", "directory usr read", 34);
    fails("directory ~/.panel", "directory ~me/.panel", 37);
    fails("user\n", "user me\n", 35);
    fails("argument 1\n", "argument 1\nargument 2\n", 10);
    fails("# A small one.", "log", 1);
}

#[test]
fn incomplete_services_are_found_too() {
    fails("program keyboard\n", "", 7);
    fails("interrupt 1\nmemory 4\nkeep running", "", 7);
    fails("use files files\n", "", 24);
    fails("use files files\n", "use files disk\n", 24);
    fails("use files files\n", "use compositor files\n", 24);
    fails("opener shell", "opener nobody", 24);
    fails("memory 4", "memory 64", 7);
    // Calling one doesn't mean waiting for it.
    fails("log\n", "calls nobody\n", 24);
    assert!(read(&LIST.replace("use files files", "use files files\ncalls files")).is_ok());
    fails("log\n", "gpu nobody\n", 24);
    assert!(read(&LIST.replace("use files files", "use files files\ngpu files")).is_ok());
    fails("log\n", "volume nobody\n", 24);
    assert!(read(&LIST.replace("use files files", "use files files\nvolume files")).is_ok());
    // So must a driver use its service.
    fails("log\n", "drives sound\n", 24);
    assert!(read(&LIST.replace("use files files", "use files files\ndrives files")).is_ok());
    // Whoever has to do with the picker must use it.
    fails("log\n", "picker\n", 24);
    fails("log\n", "ask-for-files\n", 24);
    fails("log\n", "ask-for-others\n", 24);
    let uses = "use files files\nuse picker shell\npicker\nask-for-files\nask-for-others";
    assert!(read(&LIST.replace("use files files", uses)).is_ok());
    fails(
        "argument caller ps2 panel",
        "argument caller ps2 nobody",
        17,
    );
    let allows = "argument caller ps2\nallow panel 3\nallow files 1";
    let text = LIST.replace("argument caller ps2 panel", allows);
    let list = read(&text).unwrap();
    let place = |name| list.iter().position(|s| s.name == name).unwrap();
    let byte = |name, rights: u64| (client_badge(place(name)) | rights << 5) << 32;
    assert_eq!(
        list[place("weston")].argument,
        client_badge(place("ps2")) | byte("panel", 3) | byte("files", 1) << 8,
    );
    let text = LIST.replace("panel\nframes 100", "panel\nprompts files\nframes 100");
    let list = read(&text).unwrap();
    assert_eq!(
        list[place("weston")].argument,
        client_badge(place("ps2"))
            | client_badge(place("panel")) << 32
            | client_badge(place("files")) << 16,
    );
    fails("argument caller ps2 panel", "prompts nobody", 17);
    fails("argument caller ps2 panel", "allow panel 8", 19);
    fails("argument caller ps2 panel", "allow nobody 1", 17);
    let twice = "keep when-asked

service names
program names
frames 64
keep once";
    fails("keep when-asked", twice, LIST.lines().count() + 2);
    fails("program weston\n", "program weston\nuse panel panel\n", 7);
    assert!(read("").is_err());
}

#[test]
fn too_many_uses_are_an_error() {
    let mut text = String::from("service names\nprogram names\nframes 64\nkeep answering\n");
    let mut left = MAX_USES;
    for i in 1.. {
        text += &format!("service s{i}\nprogram demo\nframes 64\nkeep once\n");
        for role in 0..left.min(8) {
            text += &format!("use r{role} names\n");
        }
        left -= left.min(8);
        if left == 0 {
            break;
        }
    }
    assert!(read(&text).is_ok());
    assert!(read(&format!("{text}use more names\n")).is_err());
}

#[test]
fn too_much_is_an_error() {
    let mut text = String::from("service names\nprogram names\nframes 64\nkeep answering\n");
    for i in 1..MAX_SERVICES {
        text += &format!("service s{i}\nprogram demo\nframes 64\nkeep once\n");
    }
    assert_eq!(read(&text).unwrap().len(), MAX_SERVICES);
    assert!(
        read(&format!(
            "{text}service more\nprogram demo\nframes 64\nkeep once\n"
        ))
        .is_err()
    );
    assert!(read(&format!("{text}{}", "log\n".repeat(MAX_EXTRAS + 1))).is_err());
    assert!(read(&format!("{text}{}", "log\n".repeat(1000))).is_err());
}

/// The places of these services, as a set.
fn set(services: &[Service], names: &[&str]) -> Set {
    let place = |name: &&str| services.iter().position(|s| s.name == *name).unwrap();
    names.iter().map(place).fold(0, |set, i| set | 1 << i)
}

const STOPPING: &str = "\
service names\nprogram names\nframes 64\nkeep answering
service ps2\nprogram keyboard\nframes 64\nuse compositor weston\ninterrupt 1\nkeep running
service weston\nprogram weston\nframes 64\ncalls gpu\nkeep answering
service gpu\nprogram gpu\nframes 64\nkeep answering
service net\nprogram net\nframes 64\nkeep answering
service netcard\nprogram netcard\nframes 64\nuse network net\nkeep answering
service launcher\nprogram launcher\nframes 64\nuse compositor weston\nkeep running
service panel\nprogram panel\nframes 64\nuse compositor weston\nuse launcher launcher\nkeep running
service terminal\nprogram terminal\nframes 64\nuse compositor weston\nuse panel panel\nkeep when-asked
service fish\nprogram fish\nframes 64\nuse console terminal\nuse network net\nstop\nkeep when-asked
service terminal-2\nprogram terminal\nframes 64\nuse compositor weston\nuse panel panel\nkeep when-asked
service fish-2\nprogram fish\nframes 64\nuse console terminal-2\nstop\nkeep when-asked
";

#[test]
fn knows_what_stops_together() {
    let mut storage = Storage::new();
    let services = parse(STOPPING, &mut storage).unwrap();
    let place = |name| services.iter().position(|s| s.name == name).unwrap();
    for (name, expected) in [
        ("netcard", &["netcard"][..]),
        // The terminal has no use without its shell, but the other one goes on.
        ("net", &["net", "netcard", "fish", "terminal"]),
        // Terminals only wait for the panel.
        ("launcher", &["launcher", "panel"]),
        ("fish", &["fish", "terminal"]),
        ("gpu", &["gpu"]),
    ] {
        let found = needing(services, place(name));
        assert_eq!(found, set(services, expected), "{name}");
    }
    assert_eq!(needing(services, 0), (1 << services.len()) - 1);
}

#[test]
fn knows_whether_a_shell_is_left() {
    let mut storage = Storage::new();
    let services = parse(STOPPING, &mut storage).unwrap();
    let all = (1 << services.len()) - 1;
    let without = |running, name| {
        let i = services.iter().position(|s| s.name == name).unwrap();
        can_start_again(services, running & !needing(services, i))
    };
    for name in ["net", "netcard", "launcher", "fish", "terminal-2"] {
        assert!(without(all, name), "{name}");
    }
    // Without these, nobody sees or reaches any shell.
    for name in ["names", "weston", "gpu", "ps2"] {
        assert!(!without(all, name), "{name}");
    }
    // The second shell isn't open.
    let one = all & !set(services, &["terminal-2", "fish-2"]);
    assert!(without(one, "netcard") && !without(one, "net") && !without(one, "fish"));
}

#[test]
fn keeps_a_shell_on_the_desktop() {
    let mut storage = Storage::new();
    let services = parse(include_str!("../../weston.services"), &mut storage).unwrap();
    let closed = [
        "terminal-2",
        "fish-2",
        "terminal-3",
        "fish-3",
        "terminal-4",
        "fish-4",
        "login",
        "home",
    ];
    let running = (1 << services.len()) - 1 & !set(services, &closed);
    let can_stop = |name: &&str| {
        let i = services.iter().position(|s| s.name == *name).unwrap();
        can_start_again(services, running & !needing(services, i))
    };
    assert!(can_start_again(services, running));
    for name in ["netcard", "soundcard", "panel", "launcher"] {
        assert!(can_stop(&name), "{name}");
    }
    for name in ["net", "sound", "compositor", "gpu", "ps2", "terminal"] {
        assert!(!can_stop(&name), "{name}");
    }
}
