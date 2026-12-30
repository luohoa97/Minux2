//! The service lists that are part of init. Images can bring their own, see
//! [`service_list`]. These are for the tests, for the other ways to start Minux, and for
//! images without one.

use abi::{rights, urgency};
use rt::screen::Flipper;

use rt::files::HOMES;
pub use service_list::{Extra, Keep, Service, Use, When, client_badge};
use service_list::{PERMISSIONS as PERMISSION_SERVICE, TPM, UPDATES, prompt_badge};

const NAMES: &[u8] = include_bytes!(env!("PROGRAM_NAMES"));
const SERIAL: &[u8] = include_bytes!(env!("PROGRAM_SERIAL"));
const ADDER: &[u8] = include_bytes!(env!("PROGRAM_ADDER"));
const DEMO: &[u8] = include_bytes!(env!("PROGRAM_DEMO"));

/// The programs that are part of init, by the names that a list from a file has for them.
pub fn inside(name: &str) -> Option<&'static [u8]> {
    Some(match name {
        "names" => NAMES,
        "memory" => MEMORY,
        "serial" => SERIAL,
        "adder" => ADDER,
        "demo" => DEMO,
        "greeter" => GREETER,
        "display" => DISPLAY,
        "keyboard" => KEYBOARD,
        "easton" => EASTON,
        "files" => FILES,
        "disk" => DISK,
        "terminal" => TERMINAL,
        "netcard" => NETCARD,
        TPM => TPM_PROGRAM,
        "net" => NET,
        "soundcard" => SOUNDCARD,
        "gpu" => GPU,
        "sound" => SOUND,
        UPDATES => UPDATES_PROGRAM,
        _ => return None,
    })
}

/// What starts if an image's own list doesn't work: fish on the whole screen, to look
/// around, and to turn the computer off. A broken list has nothing to do with the files, so
/// those are there.
pub const RESCUE: &[Service] = CONSOLE;

/// The first must be the name server, since every other program uses it.
const NAME_SERVER: Service = Service {
    name: "names",
    file: NAMES,
    loaded: None,
    argument: 0,
    frames: 64,
    urgency: urgency::NORMAL,
    uses: &[],
    shares: false,
    environment: &[],
    extras: &[],
    keep: Keep::Answering,
    takes_users_along: false,
    when: When::Always,
    forgets: false,
};

const MEMORY: &[u8] = include_bytes!(env!("PROGRAM_MEMORY"));

/// Has all memory that the others don't have for themselves, and gives it to programs when
/// they need it.
const MEMORY_SERVICE: Service = Service {
    name: "memory",
    file: MEMORY,
    // Mostly for the list of who has what.
    frames: 170,
    extras: &[Extra::Log, Extra::OwnEndpoint, Extra::AllMemory],
    takes_users_along: true,
    ..NAME_SERVER
};

const FROM_POOL: Use = Use {
    role: "memory",
    provider: "memory",
};

const ADDER_SERVICE: Service = Service {
    name: "adder",
    file: ADDER,
    ..NAME_SERVER
};

/// Listed before the services it needs, to show that the order doesn't matter.
const DEMO_CLIENT: Service = Service {
    name: "demo",
    file: DEMO,
    loaded: None,
    argument: 0,
    frames: 160,
    urgency: urgency::NORMAL,
    uses: &[
        Use {
            role: "adder",
            provider: "adder",
        },
        Use {
            role: "display",
            provider: "serial",
        },
    ],
    shares: false,
    environment: &[],
    extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(8)],
    keep: Keep::Once,
    takes_users_along: false,
    when: When::Always,
    forgets: false,
};

const GREETER: &[u8] = include_bytes!(env!("PROGRAM_GREETER"));

const SERIAL_DRIVER: Service = Service {
    name: "serial",
    file: SERIAL,
    frames: 96,
    extras: &[
        Extra::Ports(0x2f8, 0x2ff),
        Extra::Interrupt(3),
        Extra::OwnSpace,
        Extra::Memory(4),
    ],
    ..NAME_SERVER
};

const DISPLAY: &[u8] = include_bytes!(env!("PROGRAM_DISPLAY"));
const KEYBOARD: &[u8] = include_bytes!(env!("PROGRAM_KEYBOARD"));

const DISPLAY_DRIVER: Service = Service {
    name: "screen",
    file: DISPLAY,
    frames: 192,
    extras: &[Extra::Screen, Extra::OwnSpace, Extra::Memory(64)],
    ..NAME_SERVER
};

const KEYBOARD_DRIVER: Service = Service {
    name: "ps2",
    file: KEYBOARD,
    // Port 0x64 can also restart the computer, so this driver is trusted with
    // that.
    extras: &[
        Extra::Ports(0x60, 0x60),
        Extra::Ports(0x64, 0x64),
        Extra::Interrupt(1),
        Extra::Memory(4),
    ],
    urgency: urgency::HIGHEST,
    ..NAME_SERVER
};

const READ_WRITE: u8 = rights::READ | rights::WRITE;

const TERMINAL: &[u8] = include_bytes!(env!("PROGRAM_TERMINAL"));

/// A terminal in a window.
const TERMINAL_WINDOW: Service = Service {
    name: "terminal",
    file: TERMINAL,
    argument: 1,
    frames: 420,
    uses: &[Use {
        role: "compositor",
        provider: "easton",
    }],
    extras: &[Extra::OwnSpace, Extra::Memory(32), Extra::OwnEndpoint],
    takes_users_along: true,
    ..NAME_SERVER
};

/// The same on the whole screen.
const TERMINAL_SCREEN: Service = Service {
    argument: 0,
    uses: &[Use {
        role: "keyboard",
        provider: "ps2",
    }],
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(32),
        Extra::OwnEndpoint,
        Extra::Screen,
    ],
    ..TERMINAL_WINDOW
};

/// The serial port as a terminal.
const TERMINAL_SERIAL: Service = Service {
    extras: &[
        Extra::Ports(0x2f8, 0x2ff),
        Extra::Interrupt(3),
        Extra::OwnSpace,
        Extra::Memory(4),
        Extra::OwnEndpoint,
    ],
    takes_users_along: true,
    ..SERIAL_DRIVER
};

const EASTON: &[u8] = include_bytes!(env!("PROGRAM_EASTON"));

/// The compositor. Another one could take its place here.
const COMPOSITOR: Service = Service {
    name: "easton",
    file: EASTON,
    // The second service calls with this badge, and is the input driver.
    argument: client_badge(1),
    // Room for the windows of eight programs, 1024 frames each.
    frames: 8510,
    urgency: urgency::HIGH,
    extras: &[
        Extra::Screen,
        Extra::OwnSpace,
        Extra::Memory(8310),
        Extra::OwnEndpoint,
        // To choose which picture the screen shows.
        Extra::Ports(Flipper::PORTS.0, Flipper::PORTS.1),
    ],
    ..NAME_SERVER
};

const INPUT_DRIVER: Service = Service {
    argument: 1,
    uses: &[Use {
        role: "compositor",
        provider: "easton",
    }],
    extras: &[
        Extra::Ports(0x60, 0x60),
        Extra::Ports(0x64, 0x64),
        Extra::Interrupt(1),
        Extra::Memory(4),
        Extra::Interrupt(12),
        // Where QEMU says where the mouse is.
        Extra::Ports(0x5658, 0x565b),
    ],
    // It waits for the hardware, and never for calls.
    keep: Keep::Running,
    ..KEYBOARD_DRIVER
};

/// What people get.
pub const DESKTOP: &[Service] = &[
    NAME_SERVER,
    INPUT_DRIVER,
    COMPOSITOR,
    TERMINAL_WINDOW,
    Service {
        extras: &with_extra::<14>(&desktop_fish_extras(), CALLS_UPDATES),
        ..EASTON_FISH
    },
    updated_by(DISK_DRIVER, 13),
    updated_by(SECOND_DISK_DRIVER, 13),
    FILE_SERVICE_ON_DISKS,
    NETWORK_SERVICE,
    CARD_DRIVER,
    SOUND_SERVICE,
    SOUND_CARD_DRIVER,
    MEMORY_SERVICE,
    UPDATES_SERVICE,
];
const _: () = check_updates(DESKTOP);

/// The same without internet and sound. It ends with fish.
pub const DESKTOP_ONCE: &[Service] = &[
    NAME_SERVER,
    INPUT_DRIVER,
    COMPOSITOR,
    TERMINAL_WINDOW,
    Service {
        keep: Keep::Once,
        ..OFFLINE_EASTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    MEMORY_SERVICE,
];

/// One fish that comes back, and one that ends all this. The second waits for the
/// first, so that their windows always open in the same order.
pub const TWO_SHELLS: &[Service] = &[
    NAME_SERVER,
    INPUT_DRIVER,
    COMPOSITOR,
    TERMINAL_WINDOW,
    OFFLINE_EASTON_FISH,
    Service {
        name: "second",
        uses: &[
            Use {
                role: "compositor",
                provider: "easton",
            },
            Use {
                role: "first",
                provider: "fish",
            },
        ],
        ..TERMINAL_WINDOW
    },
    Service {
        name: "other",
        uses: &[
            FROM_POOL,
            Use {
                role: "console",
                provider: "second",
            },
            Use {
                role: "compositor",
                provider: "easton",
            },
            FROM_FILES,
        ],
        keep: Keep::Once,
        ..OFFLINE_EASTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    MEMORY_SERVICE,
];

/// Weston or labwc. The programs for a desktop run with either.
const DESKTOP_COMPOSITOR: &str = "compositor";

/// Weston, which can take Easton's place. Its program is only in the images that use
/// it.
const WESTON: Service = Service {
    name: DESKTOP_COMPOSITOR,
    file: &[],
    loaded: Some("weston"),
    // As for Easton, and in the upper half the badge of the fourth service, which draws
    // the panel and the background.
    argument: client_badge(1) | client_badge(3) << 32,
    // Most of it is Mesa, for the graphics card.
    frames: 5800,
    urgency: urgency::HIGH,
    uses: &[FROM_FILES, FROM_POOL],
    // It makes a path from this, but there is no such directory.
    environment: &[("XDG_RUNTIME_DIR", "/var/run")],
    extras: &[
        Extra::OwnSpace,
        // Page tables for its pictures. All else comes from the pool.
        Extra::Memory(128),
        Extra::OwnEndpoint,
        Extra::Log,
        WESTON_SETTINGS,
        Extra::Pool,
        CALLS_SCREEN,
        // Without 3D commands, the CPU draws.
        USES_GPU,
    ],
    // It waits for the card, and that for the computer's GPU, which can be busy.
    keep: Keep::AnsweringSlowly,
    ..NAME_SERVER
};

const GPU: &[u8] = include_bytes!(env!("PROGRAM_GPU"));

/// The driver for the screen of a desktop. Only the compositor uses it, so nobody else can put
/// anything there.
pub const SCREEN_DRIVER: Service = Service {
    name: "gpu",
    file: GPU,
    // It has the pictures of the compositor and the memory of other programs mapped, so it
    // has to end with the pool.
    uses: &[FROM_POOL],
    frames: 320,
    urgency: urgency::HIGH,
    extras: &[
        Extra::Virtio(virtio::kind::GRAPHICS, 0),
        Extra::Dma,
        // What it uses without a graphics card.
        Extra::Screen,
        Extra::Ports(Flipper::PORTS.0, Flipper::PORTS.1),
        Extra::OwnSpace,
        Extra::Memory(128),
        Extra::Log,
        // For programs that use the card's 3D commands.
        Extra::OwnEndpoint,
        Extra::Pool,
    ],
    ..NAME_SERVER
};

/// Lets a program use the card's 3D commands, which has nothing to do with the screen.
const USES_GPU: Extra = Extra::Gpu(SCREEN_DRIVER.name);

/// Lets a compositor use the screen, and go on when the driver crashes.
const CALLS_SCREEN: Extra = Extra::Calls(SCREEN_DRIVER.name);

const USES_WESTON: &[Use] = &[Use {
    role: "compositor",
    provider: DESKTOP_COMPOSITOR,
}];

const WESTON_INPUT_DRIVER: Service = Service {
    uses: USES_WESTON,
    ..INPUT_DRIVER
};

const FROM_FILES: Use = Use {
    role: "files",
    provider: "files",
};

/// Settings for Weston and its programs.
const WESTON_SETTINGS: Extra = Extra::Directory("/etc/xdg/weston", rights::READ);

/// The fonts, and which of them to use for what.
const FONTS: Extra = Extra::Directory("/usr/share/fonts", rights::READ);
const FONT_SETTINGS: Extra = Extra::Directory("/etc/fonts", rights::READ);

/// Weston's own program for the panel and the background.
const WESTON_PANEL: Service = Service {
    name: "panel",
    file: &[],
    loaded: Some("weston-panel"),
    argument: 0,
    frames: 1500,
    uses: &[USES_WESTON[0], FROM_FILES, FROM_POOL],
    // Any directory would do, since a program can't choose its compositor.
    environment: &[("XDG_RUNTIME_DIR", "/var/run")],
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Log,
        WESTON_SETTINGS,
        Extra::Directory("/usr/share/backgrounds", rights::READ),
        Extra::Opener(TERMINALS),
        FONTS,
        FONT_SETTINGS,
        Extra::Pool,
    ],
    when: When::LoggedIn,
    keep: Keep::Running,
    ..NAME_SERVER
};

/// What the panel uses where it can start every program with a window.
const PANEL_WITH_LAUNCHER: &[Use] = &[
    USES_WESTON[0],
    FROM_FILES,
    FROM_POOL,
    Use {
        role: "launcher",
        provider: "launcher",
    },
];

/// Terminals come from init, because each has a fish of its own.
const fn panel_extras(terminals: &'static [&'static str]) -> [Extra<'static>; 9] {
    [
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Log,
        WESTON_SETTINGS,
        Extra::Directory("/usr/share/backgrounds", rights::READ),
        Extra::Opener(terminals),
        FONTS,
        FONT_SETTINGS,
        Extra::Pool,
    ]
}

/// Starts programs with a window for whoever says their name, so they need no place in this
/// list. It has what they may need, and gives each only what its file of needs says.
/// They end with it.
const LAUNCHER: Service = Service {
    name: "launcher",
    file: &[],
    loaded: Some("launcher"),
    argument: 0,
    frames: 800,
    uses: &[
        FROM_POOL,
        USES_WESTON[0],
        FROM_FILES,
        Use {
            role: "network",
            provider: "net",
        },
        Use {
            role: "sound",
            provider: "sound",
        },
        Use {
            role: "picker",
            provider: "picker",
        },
    ],
    // Some of these have memory from the launcher's account.
    shares: true,
    when: When::LoggedIn,
    environment: &[("PATH", "/usr/bin"), ("LANG", "C.UTF-8")],
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Pool,
        Extra::OwnEndpoint,
        Extra::Directory("/usr", rights::READ),
        Extra::Directory("/etc", rights::READ),
        Extra::Directory("~", READ_WRITE),
        Extra::Directory("/var/tmp", READ_WRITE),
        Extra::Network("*"),
        Extra::Sound,
        Extra::Picker,
        USES_GPU,
    ],
    // Loading a large program takes a while, and it answers nobody then. A restart would end
    // everything that it started.
    keep: Keep::Running,
    ..NAME_SERVER
};

const WESTON_TERMINAL: Service = Service {
    file: &[],
    loaded: Some("weston-terminal"),
    argument: 0,
    frames: 1600,
    uses: &[USES_WESTON[0], FROM_FILES, FROM_POOL],
    environment: WESTON_PANEL.environment,
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::OwnEndpoint,
        Extra::Log,
        WESTON_SETTINGS,
        FONTS,
        FONT_SETTINGS,
        Extra::Pool,
    ],
    // Nobody checks whether it answers, because it can take many seconds until it has
    // loaded its fonts.
    keep: Keep::Running,
    when: When::LoggedIn,
    ..TERMINAL_WINDOW
};

/// Asks the user where to save something, for programs that must not see their files. It
/// only has a window while it asks.
const PICKER: Service = Service {
    name: "picker",
    file: &[],
    loaded: Some("picker"),
    argument: 0,
    // Newer compilers make its program larger.
    frames: 1600,
    uses: &[USES_WESTON[0], FROM_FILES, FROM_POOL],
    when: When::LoggedIn,
    environment: &[("XDG_RUNTIME_DIR", "/var/run")],
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::OwnEndpoint,
        Extra::Log,
        Extra::Directory("~", READ_WRITE),
        FONTS,
        FONT_SETTINGS,
        Extra::Pool,
    ],
    keep: Keep::AnsweringSlowly,
    ..NAME_SERVER
};

/// Decides what a downloaded program gets beyond what it starts with, and remembers what the
/// user said. Shells hand it what that could be, and it has nothing else to give.
const PERMISSIONS: Service = Service {
    name: PERMISSION_SERVICE,
    file: &[],
    loaded: Some("give-permission"),
    argument: 0,
    frames: 400,
    uses: &[FROM_FILES, FROM_POOL],
    // Each user has their own answers.
    when: When::LoggedIn,
    environment: &[],
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::OwnEndpoint,
        Extra::Log,
        // No shell has this one, so no program can write an answer there.
        Extra::Directory("/var/lib/permissions", READ_WRITE),
        Extra::Calls(QUESTIONS.name),
        Extra::Pool,
    ],
    keep: Keep::AnsweringSlowly,
    ..NAME_SERVER
};

/// Draws the questions of [`PERMISSIONS`]. Only the compositor knows that it may cover
/// everything else. It has nothing to give, and only says what the user chose.
const QUESTIONS: Service = Service {
    name: "ask-permission",
    file: &[],
    loaded: Some("ask-permission"),
    argument: 0,
    frames: 1600,
    uses: &[USES_WESTON[0], FROM_FILES, FROM_POOL],
    when: When::LoggedIn,
    environment: &[("XDG_RUNTIME_DIR", "/var/run")],
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Log,
        FONTS,
        FONT_SETTINGS,
        Extra::Pool,
    ],
    keep: Keep::AnsweringSlowly,
    ..NAME_SERVER
};

/// The argument of a compositor where the service at this place is [`QUESTIONS`].
const fn with_prompts(compositor: Service, place: usize) -> u64 {
    compositor.argument | prompt_badge(client_badge(place))
}

/// What the shell in a terminal of Weston uses.
macro_rules! uses_terminal {
    ($terminal:literal $(, $role:literal: $provider:literal)*) => {
        &[
            FROM_POOL,
            Use {
                role: "console",
                provider: $terminal,
            },
            Use {
                role: "compositor",
                provider: DESKTOP_COMPOSITOR,
            },
            Use {
                role: "files",
                provider: "files",
            },
            $(Use {
                role: $role,
                provider: $provider,
            },)*
        ]
    };
}

/// Which programs may do more in labwc than show their own windows, by their places in the
/// list. `input` is the driver for the keyboard and the mouse.
const fn labwc_argument(input: usize, programs: &[(usize, u8)]) -> u64 {
    assert!(programs.len() <= 4);
    let mut argument = crate::client_badge(input);
    let mut i = 0;
    while i < programs.len() {
        let (place, rights) = programs[i];
        let badge = crate::client_badge(place);
        assert!(badge < 32 && rights < 8);
        argument |= (badge | (rights as u64) << 5) << (32 + 8 * i);
        i += 1;
    }
    argument
}

/// Place panels, backgrounds and notifications.
const PLACE_LAYERS: u8 = 1;
/// See all windows by name, and control them.
const CONTROL_WINDOWS: u8 = 2;
/// See what's on the screen.
const TAKE_SCREENSHOTS: u8 = 4;

const fn labwc_extras(opens: &'static [&'static str]) -> [Extra<'static>; 11] {
    [
        Extra::OwnSpace,
        // As for Weston.
        Extra::Memory(128),
        Extra::OwnEndpoint,
        Extra::Log,
        Extra::Directory("/etc/xdg/labwc", rights::READ),
        FONTS,
        FONT_SETTINGS,
        Extra::Pool,
        CALLS_SCREEN,
        USES_GPU,
        // LXQt has the launcher in its place.
        Extra::Opener(opens),
    ]
}

/// labwc, which can take Weston's place. Its program is only in the images that use it.
const LABWC: Service = Service {
    loaded: Some("labwc"),
    argument: labwc_argument(1, &[]),
    // As for Weston, most of it is Mesa.
    frames: 7200,
    uses: &[FROM_FILES, FROM_POOL],
    environment: &[
        ("XDG_RUNTIME_DIR", "/var/run"),
        // The one command in its settings that opens a terminal.
        ("TERMINAL", "weston-terminal"),
    ],
    extras: &labwc_extras(TERMINALS),
    ..WESTON
};

/// The terminals that the panel can open, each with a fish that waits for it.
const TERMINALS: &[&str] = &["terminal", "terminal-2", "terminal-3", "terminal-4"];

/// Not the first one.
const MORE_TERMINAL: Service = Service {
    name: TERMINALS[1],
    keep: Keep::WhenAsked,
    ..WESTON_TERMINAL
};

/// What a terminal uses where there is a panel. It starts after that, because otherwise its
/// window could be under the panel. When the panel crashes, the terminal stays.
const AFTER_PANEL: &[Use] = &[
    USES_WESTON[0],
    FROM_FILES,
    FROM_POOL,
    Use {
        role: "panel",
        provider: "panel",
    },
];

/// Knows the users, and tells init who is logged in. Nobody else can read its files.
const ACCOUNTS_SERVICE: Service = Service {
    name: "accounts",
    file: &[],
    loaded: Some("accounts"),
    frames: 400,
    uses: &[FROM_FILES, FROM_POOL],
    extras: &[
        Extra::Log,
        Extra::Directory("/var/lib/accounts", READ_WRITE),
        // To make homes, and to remove them.
        Extra::Directory(HOMES, READ_WRITE),
        Extra::Directory(CONTAINERS, READ_WRITE),
        // KDE's pictures for users, and the one that each has.
        Extra::Directory("/usr/share/plasma/avatars", rights::READ),
        Extra::Directory("/var/lib/AccountsService/icons", READ_WRITE),
        Extra::OwnSpace,
        Extra::Memory(64),
        // Checking a password takes up to 64 MB for a moment.
        Extra::Pool,
        Extra::OwnEndpoint,
        Extra::Sessions,
        // It also works without one, or while that driver starts again.
        Extra::Calls(TPM),
    ],
    keep: Keep::AnsweringSlowly,
    ..NAME_SERVER
};

const TPM_PROGRAM: &[u8] = include_bytes!(env!("PROGRAM_TPM"));

/// The driver of the TPM, for the keys of encrypted homes.
const TPM_DRIVER: Service = Service {
    name: TPM,
    file: TPM_PROGRAM,
    frames: 96,
    extras: &[Extra::Log, Extra::Tpm, Extra::OwnSpace, Extra::Memory(8)],
    // The chip can take a few seconds.
    keep: Keep::AnsweringSlowly,
    ..NAME_SERVER
};

const FROM_ACCOUNTS: Use = Use {
    role: "accounts",
    provider: "accounts",
};

/// Runs while nobody is logged in.
const LOGIN_SCREEN: Service = Service {
    name: "login",
    file: &[],
    loaded: Some("login"),
    frames: 1600,
    uses: &[USES_WESTON[0], FROM_FILES, FROM_POOL, FROM_ACCOUNTS],
    when: When::LoggedOut,
    environment: WESTON_PANEL.environment,
    extras: &[
        Extra::Log,
        FONTS,
        FONT_SETTINGS,
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Pool,
        Extra::LogIn,
        Extra::Power,
    ],
    // Checking a password takes it a while, and it answers nobody.
    keep: Keep::Running,
    ..NAME_SERVER
};

/// These extras and one more.
const fn with_extra<const N: usize>(
    extras: &[Extra<'static>],
    more: Extra<'static>,
) -> [Extra<'static>; N] {
    assert!(extras.len() + 1 == N);
    let mut all = [more; N];
    let mut i = 0;
    while i < extras.len() {
        all[i] = extras[i];
        i += 1;
    }
    all
}

/// With accounts, for `user` and `logout`, and with [`UPDATES_SERVICE`], for `system`.
const ACCOUNTS_FISH: Service = Service {
    uses: uses_terminal!("terminal", "network": "net", "sound": "sound", "picker": "picker", "accounts": "accounts"),
    extras: &with_extra::<18>(
        &with_extra::<17>(&weston_fish_extras(), Extra::Accounts),
        CALLS_UPDATES,
    ),
    ..WESTON_FISH
};

/// With accounts, which say whether it's the user who answers.
const ACCOUNTS_QUESTIONS: Service = Service {
    uses: &[USES_WESTON[0], FROM_FILES, FROM_POOL, FROM_ACCOUNTS],
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Log,
        FONTS,
        FONT_SETTINGS,
        Extra::Pool,
        Extra::Confirm,
    ],
    ..QUESTIONS
};

/// The same for the button that logs out.
const ACCOUNTS_LAUNCHER: Service = Service {
    uses: &{
        assert!(LAUNCHER.uses.len() == 6);
        let [a, b, c, d, e, f] = *LAUNCHER.uses.first_chunk().unwrap();
        [a, b, c, d, e, f, FROM_ACCOUNTS]
    },
    extras: &with_extra::<{ LAUNCHER.extras.len() + 1 }>(LAUNCHER.extras, Extra::Accounts),
    ..LAUNCHER
};

/// What people get, with Weston instead of Easton. It starts without any window.
pub const WESTON_DESKTOP: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    Service {
        // The login screen takes the panel's place while nobody is logged in.
        argument: with_prompts(WESTON, 21) | client_badge(26) << 48,
        forgets: true,
        ..WESTON
    },
    Service {
        uses: PANEL_WITH_LAUNCHER,
        extras: &panel_extras(TERMINALS),
        ..WESTON_PANEL
    },
    Service {
        keep: Keep::WhenAsked,
        uses: AFTER_PANEL,
        ..WESTON_TERMINAL
    },
    Service {
        keep: Keep::WhenAsked,
        ..ACCOUNTS_FISH
    },
    updated_by(DISK_DRIVER, 29),
    updated_by(SECOND_DISK_DRIVER, 29),
    FILE_SERVICE_ON_DISKS,
    NETWORK_SERVICE,
    CARD_DRIVER,
    SOUND_SERVICE,
    SOUND_CARD_DRIVER,
    Service {
        name: "terminal-2",
        uses: AFTER_PANEL,
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-2",
        uses: uses_terminal!("terminal-2", "network": "net", "sound": "sound", "picker": "picker", "accounts": "accounts"),
        keep: Keep::WhenAsked,
        ..ACCOUNTS_FISH
    },
    Service {
        name: "terminal-3",
        uses: AFTER_PANEL,
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-3",
        uses: uses_terminal!("terminal-3", "network": "net", "sound": "sound", "picker": "picker", "accounts": "accounts"),
        keep: Keep::WhenAsked,
        ..ACCOUNTS_FISH
    },
    Service {
        name: "terminal-4",
        uses: AFTER_PANEL,
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-4",
        uses: uses_terminal!("terminal-4", "network": "net", "sound": "sound", "picker": "picker", "accounts": "accounts"),
        keep: Keep::WhenAsked,
        ..ACCOUNTS_FISH
    },
    PICKER,
    PERMISSIONS,
    ACCOUNTS_QUESTIONS,
    ACCOUNTS_LAUNCHER,
    MEMORY_SERVICE,
    SCREEN_DRIVER,
    ACCOUNTS_SERVICE,
    LOGIN_SCREEN,
    HOME_SERVICE,
    TPM_DRIVER,
    UPDATES_SERVICE,
];
const _: () = check_updates(WESTON_DESKTOP);

/// The same with labwc. A right click opens a menu for terminals.
pub const LABWC_DESKTOP: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    Service {
        argument: with_prompts(LABWC, 20),
        forgets: true,
        ..LABWC
    },
    Service {
        keep: Keep::WhenAsked,
        ..WESTON_TERMINAL
    },
    Service {
        keep: Keep::WhenAsked,
        ..ACCOUNTS_FISH
    },
    updated_by(DISK_DRIVER, 27),
    updated_by(SECOND_DISK_DRIVER, 27),
    FILE_SERVICE_ON_DISKS,
    NETWORK_SERVICE,
    CARD_DRIVER,
    SOUND_SERVICE,
    SOUND_CARD_DRIVER,
    Service {
        name: "terminal-2",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-2",
        uses: uses_terminal!("terminal-2", "network": "net", "sound": "sound", "picker": "picker", "accounts": "accounts"),
        keep: Keep::WhenAsked,
        ..ACCOUNTS_FISH
    },
    Service {
        name: "terminal-3",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-3",
        uses: uses_terminal!("terminal-3", "network": "net", "sound": "sound", "picker": "picker", "accounts": "accounts"),
        keep: Keep::WhenAsked,
        ..ACCOUNTS_FISH
    },
    Service {
        name: "terminal-4",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-4",
        uses: uses_terminal!("terminal-4", "network": "net", "sound": "sound", "picker": "picker", "accounts": "accounts"),
        keep: Keep::WhenAsked,
        ..ACCOUNTS_FISH
    },
    PICKER,
    PERMISSIONS,
    ACCOUNTS_QUESTIONS,
    MEMORY_SERVICE,
    SCREEN_DRIVER,
    ACCOUNTS_SERVICE,
    LOGIN_SCREEN,
    HOME_SERVICE,
    TPM_DRIVER,
    UPDATES_SERVICE,
];
const _: () = check_updates(LABWC_DESKTOP);

/// The same, but it ends with fish, and has only one.
pub const ONLINE_WESTON_ONCE: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    Service {
        argument: with_prompts(WESTON, 15),
        ..WESTON
    },
    Service {
        // That one always runs, so nothing opens another.
        uses: PANEL_WITH_LAUNCHER,
        extras: &panel_extras(&[WESTON_TERMINAL.name]),
        ..WESTON_PANEL
    },
    Service {
        uses: AFTER_PANEL,
        ..WESTON_TERMINAL
    },
    Service {
        keep: Keep::Once,
        ..WESTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    NETWORK_SERVICE,
    CARD_DRIVER,
    SOUND_SERVICE,
    SOUND_CARD_DRIVER,
    PICKER,
    PERMISSIONS,
    QUESTIONS,
    LAUNCHER,
    MEMORY_SERVICE,
    SCREEN_DRIVER,
];

/// With a program that doesn't get enough memory to start, and nothing else that it needs.
pub const WESTON_CRAMPED: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    WESTON,
    Service {
        // Without a launcher, the second button uses this.
        extras: &[
            Extra::OwnSpace,
            Extra::Memory(64),
            Extra::Log,
            WESTON_SETTINGS,
            Extra::Directory("/usr/share/backgrounds", rights::READ),
            Extra::Opener(&[WESTON_TERMINAL.name]),
            FONTS,
            FONT_SETTINGS,
            Extra::Opener(&["large"]),
            Extra::Pool,
        ],
        ..WESTON_PANEL
    },
    Service {
        uses: AFTER_PANEL,
        ..WESTON_TERMINAL
    },
    Service {
        keep: Keep::Once,
        ..OFFLINE_WESTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    Service {
        name: "large",
        loaded: Some("weston-terminal"),
        // Enough for the program or for its extra memory, but not for both.
        frames: 3000,
        uses: USES_WESTON,
        extras: &[Extra::Window, Extra::OwnSpace, Extra::Memory(2900)],
        keep: Keep::WhenAsked,
        ..NAME_SERVER
    },
    MEMORY_SERVICE,
    SCREEN_DRIVER,
];

/// That without internet, and with more terminals.
pub const WESTON_ONCE: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    WESTON,
    WESTON_PANEL,
    Service {
        uses: AFTER_PANEL,
        ..WESTON_TERMINAL
    },
    Service {
        keep: Keep::Once,
        ..OFFLINE_WESTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    Service {
        name: "terminal-2",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-2",
        uses: uses_terminal!("terminal-2"),
        keep: Keep::WhenAsked,
        ..OFFLINE_WESTON_FISH
    },
    Service {
        name: "terminal-3",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-3",
        uses: uses_terminal!("terminal-3"),
        keep: Keep::WhenAsked,
        ..OFFLINE_WESTON_FISH
    },
    Service {
        name: "terminal-4",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-4",
        uses: uses_terminal!("terminal-4"),
        keep: Keep::WhenAsked,
        ..OFFLINE_WESTON_FISH
    },
    MEMORY_SERVICE,
    SCREEN_DRIVER,
];

/// labwc with a program like any other, one with the rights of a panel, and one that may only
/// take screenshots. All of them check that this is what they can do.
pub const LABWC_RIGHTS: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    Service {
        argument: labwc_argument(
            1,
            &[(4, PLACE_LAYERS | CONTROL_WINDOWS), (5, TAKE_SCREENSHOTS)],
        ),
        extras: &labwc_extras(&["ordinary"]),
        ..LABWC
    },
    RIGHTS_TEST,
    Service {
        name: "panel",
        argument: 20 + (PLACE_LAYERS | CONTROL_WINDOWS) as u64,
        ..RIGHTS_TEST
    },
    Service {
        name: "camera",
        argument: 20 + TAKE_SCREENSHOTS as u64,
        ..RIGHTS_TEST
    },
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    MEMORY_SERVICE,
    SCREEN_DRIVER,
];

/// Weston with a program that isn't the one for questions about permissions.
pub const WESTON_RIGHTS: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    WESTON,
    Service {
        argument: 28,
        ..RIGHTS_TEST
    },
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    MEMORY_SERVICE,
    SCREEN_DRIVER,
];

/// The argument is 20 and the rights that it should have.
const RIGHTS_TEST: Service = Service {
    name: "ordinary",
    loaded: Some("ctests"),
    argument: 20,
    frames: 4600,
    uses: USES_WESTON,
    environment: WESTON_PANEL.environment,
    extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(2048)],
    ..DEMO_CLIENT
};

/// labwc without internet. It ends with the first fish.
pub const LABWC_ONCE: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    LABWC,
    WESTON_TERMINAL,
    Service {
        keep: Keep::Once,
        ..OFFLINE_WESTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    Service {
        name: "terminal-2",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-2",
        uses: uses_terminal!("terminal-2"),
        keep: Keep::WhenAsked,
        ..OFFLINE_WESTON_FISH
    },
    Service {
        name: "terminal-3",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-3",
        uses: uses_terminal!("terminal-3"),
        keep: Keep::WhenAsked,
        ..OFFLINE_WESTON_FISH
    },
    Service {
        name: "terminal-4",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-4",
        uses: uses_terminal!("terminal-4"),
        keep: Keep::WhenAsked,
        ..OFFLINE_WESTON_FISH
    },
    MEMORY_SERVICE,
    SCREEN_DRIVER,
];

/// That of one fish, but the compositor crashes when someone presses F12.
pub const FRAGILE: &[Service] = &[
    NAME_SERVER,
    INPUT_DRIVER,
    Service {
        argument: COMPOSITOR.argument | 88 << 32,
        ..COMPOSITOR
    },
    TERMINAL_WINDOW,
    Service {
        keep: Keep::Once,
        ..OFFLINE_EASTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    MEMORY_SERVICE,
];

/// Without windows: the terminal has the whole screen.
pub const CONSOLE: &[Service] = &[
    NAME_SERVER,
    KEYBOARD_DRIVER,
    TERMINAL_SCREEN,
    Service {
        extras: &with_extra::<12>(&fish_extras_offline(), CALLS_UPDATES),
        ..CONSOLE_FISH
    },
    updated_by(DISK_DRIVER, 8),
    updated_by(SECOND_DISK_DRIVER, 8),
    FILE_SERVICE_ON_DISKS,
    MEMORY_SERVICE,
    UPDATES_SERVICE,
];
const _: () = check_updates(CONSOLE);

/// The same, but it ends with fish.
pub const CONSOLE_ONCE: &[Service] = &[
    NAME_SERVER,
    KEYBOARD_DRIVER,
    TERMINAL_SCREEN,
    Service {
        keep: Keep::Once,
        ..CONSOLE_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    MEMORY_SERVICE,
];

const fn fish_extras() -> [Extra<'static>; 12] {
    let [a, b, c, d, e, f, g, h, i, j, k] = fish_extras_offline();
    [a, b, c, d, e, f, g, h, i, j, k, Extra::Network("*")]
}

/// The same with sound, for a desktop.
const fn desktop_fish_extras() -> [Extra<'static>; 13] {
    let [a, b, c, d, e, f, g, h, i, j, k, l] = fish_extras();
    [a, b, c, d, e, f, g, h, i, j, k, l, Extra::Sound]
}

/// The commands of the system, its settings, and a place for files. Everything but `/var`
/// belongs to the system.
const fn fish_extras_offline() -> [Extra<'static>; 11] {
    [
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Pool,
        // For `service`, `pstree`, `poweroff` and `reboot`.
        Extra::Services,
        Extra::Restart,
        Extra::Stop,
        Extra::Power,
        Extra::Directory("/usr", rights::READ),
        Extra::Directory("/etc", rights::READ),
        Extra::Directory("~", READ_WRITE),
        Extra::Directory("/var/tmp", READ_WRITE),
    ]
}

const FISH_ENVIRONMENT: &[(&str, &str)] = &[
    ("PATH", "/usr/bin"),
    ("LANG", "C.UTF-8"),
    ("TERM", "xterm-256color"),
];

/// That and one more.
const fn fish_environment_with(
    more: (&'static str, &'static str),
) -> [(&'static str, &'static str); FISH_ENVIRONMENT.len() + 1] {
    let mut all = [more; FISH_ENVIRONMENT.len() + 1];
    let (first, _) = all.split_at_mut(FISH_ENVIRONMENT.len());
    first.copy_from_slice(FISH_ENVIRONMENT);
    all
}

/// Fish with a console, internet and files.
const SERIAL_FISH: Service = Service {
    name: "fish",
    file: &[],
    loaded: Some("fish"),
    argument: 0,
    frames: 3100,
    urgency: urgency::NORMAL,
    uses: &[
        FROM_POOL,
        Use {
            role: "console",
            provider: "serial",
        },
        Use {
            role: "network",
            provider: "net",
        },
        FROM_FILES,
    ],
    shares: true,
    // It makes its home if that's missing, and starts there.
    environment: FISH_ENVIRONMENT,
    // People type the hosts that programs may reach, so fish itself has all.
    extras: &fish_extras(),
    keep: Keep::Running,
    takes_users_along: false,
    when: When::LoggedIn,
    forgets: false,
};

/// Its programs can open windows. Fish itself has no use for that.
const EASTON_FISH: Service = Service {
    uses: &[
        FROM_POOL,
        Use {
            role: "console",
            provider: "terminal",
        },
        Use {
            role: "compositor",
            provider: "easton",
        },
        Use {
            role: "network",
            provider: "net",
        },
        Use {
            role: "sound",
            provider: "sound",
        },
        FROM_FILES,
    ],
    extras: &desktop_fish_extras(),
    ..SERIAL_FISH
};

/// Without internet and sound.
const OFFLINE_EASTON_FISH: Service = Service {
    uses: &[
        FROM_POOL,
        Use {
            role: "console",
            provider: "terminal",
        },
        Use {
            role: "compositor",
            provider: "easton",
        },
        FROM_FILES,
    ],
    extras: &fish_extras_offline(),
    ..EASTON_FISH
};

/// The same with a picker, for a desktop with a browser, with the graphics card, and with a
/// way to ask what a downloaded program may do.
const fn weston_fish_extras() -> [Extra<'static>; 16] {
    let [a, b, c, d, e, f, g, h, i, j, k, l, m] = desktop_fish_extras();
    let asks = Extra::Calls(PERMISSION_SERVICE);
    [
        a,
        b,
        c,
        d,
        e,
        f,
        g,
        h,
        i,
        j,
        k,
        l,
        m,
        Extra::Picker,
        USES_GPU,
        asks,
    ]
}

/// This also says which browser opens links.
const WESTON_FISH: Service = Service {
    uses: uses_terminal!("terminal", "network": "net", "sound": "sound", "picker": "picker"),
    environment: &fish_environment_with(("BROWSER", "netsurf")),
    extras: &weston_fish_extras(),
    ..EASTON_FISH
};

const fn offline_weston_fish_extras() -> [Extra<'static>; 12] {
    let [a, b, c, d, e, f, g, h, i, j, k] = fish_extras_offline();
    [a, b, c, d, e, f, g, h, i, j, k, USES_GPU]
}

/// Without internet and sound.
const OFFLINE_WESTON_FISH: Service = Service {
    uses: uses_terminal!("terminal"),
    environment: FISH_ENVIRONMENT,
    extras: &offline_weston_fish_extras(),
    ..WESTON_FISH
};

/// Without internet.
const CONSOLE_FISH: Service = Service {
    uses: &[
        FROM_POOL,
        Use {
            role: "console",
            provider: "terminal",
        },
        Use {
            role: "files",
            provider: "files",
        },
    ],
    extras: &fish_extras_offline(),
    ..SERIAL_FISH
};

/// Fish at the serial port. It ends with fish.
pub const FISH_ONCE: &[Service] = &[
    NAME_SERVER,
    TERMINAL_SERIAL,
    Service {
        keep: Keep::Once,
        ..SERIAL_FISH
    },
    NETWORK_SERVICE,
    CARD_DRIVER,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    MEMORY_SERVICE,
];

const fn gpu_fish_extras() -> [Extra<'static>; 13] {
    let [a, b, c, d, e, f, g, h, i, j, k, l] = fish_extras();
    [a, b, c, d, e, f, g, h, i, j, k, l, USES_GPU]
}

/// Fish at the serial port, whose programs can use the graphics card. Nobody uses the
/// screen.
pub const FISH_WITH_GPU: &[Service] = &[
    NAME_SERVER,
    TERMINAL_SERIAL,
    Service {
        keep: Keep::Once,
        extras: &gpu_fish_extras(),
        ..SERIAL_FISH
    },
    NETWORK_SERVICE,
    CARD_DRIVER,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    MEMORY_SERVICE,
    SCREEN_DRIVER,
];

/// Fish at the serial port, with a memory service that crashes when nothing is left.
pub const MEMORY_CRASHES: &[Service] = &[
    NAME_SERVER,
    TERMINAL_SERIAL,
    Service {
        keep: Keep::Once,
        ..SERIAL_FISH
    },
    NETWORK_SERVICE,
    CARD_DRIVER,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    Service {
        argument: 1,
        ..MEMORY_SERVICE
    },
];

/// Without any screen: the shell is at the serial port.
pub const HEADLESS: &[Service] = &[
    NAME_SERVER,
    TERMINAL_SERIAL,
    Service {
        extras: &with_extra::<13>(&fish_extras(), CALLS_UPDATES),
        ..SERIAL_FISH
    },
    NETWORK_SERVICE,
    CARD_DRIVER,
    updated_by(DISK_DRIVER, 9),
    updated_by(SECOND_DISK_DRIVER, 9),
    FILE_SERVICE_ON_DISKS,
    MEMORY_SERVICE,
    UPDATES_SERVICE,
];
const _: () = check_updates(HEADLESS);

/// Shows what is typed.
pub const TYPING: &[Service] = &[
    NAME_SERVER,
    DISPLAY_DRIVER,
    KEYBOARD_DRIVER,
    Service {
        argument: 6,
        uses: &[
            Use {
                role: "display",
                provider: "screen",
            },
            Use {
                role: "keyboard",
                provider: "ps2",
            },
        ],
        ..DEMO_CLIENT
    },
];

pub const NORMAL: &[Service] = &[NAME_SERVER, DEMO_CLIENT, ADDER_SERVICE, SERIAL_DRIVER];

/// A service that is written in Blood, and two clients.
pub const BLOOD: &[Service] = &[
    NAME_SERVER,
    SERIAL_DRIVER,
    Service {
        name: "greeter",
        file: GREETER,
        // Blood's runtime wants a few megabytes at once.
        frames: 1200,
        uses: &[Use {
            role: "display",
            provider: "serial",
        }],
        extras: &[Extra::OwnSpace, Extra::Memory(1024)],
        ..NAME_SERVER
    },
    Service {
        argument: 3,
        uses: &[Use {
            role: "greeter",
            provider: "greeter",
        }],
        ..DEMO_CLIENT
    },
    Service {
        name: "stranger",
        argument: 4,
        uses: &[],
        ..DEMO_CLIENT
    },
];

/// One service crashes when asked to, and another whenever it starts.
pub const CRASHES: &[Service] = &[
    NAME_SERVER,
    ADDER_SERVICE,
    Service {
        name: "crasher",
        argument: 1,
        uses: &[Use {
            role: "adder",
            provider: "adder",
        }],
        ..DEMO_CLIENT
    },
    Service {
        name: "hopeless",
        argument: 2,
        uses: &[],
        keep: Keep::Answering,
        ..DEMO_CLIENT
    },
];

const FILES: &[u8] = include_bytes!(env!("PROGRAM_FILES"));

/// Who has files comes from [`Extra::Directory`]. A program can't do anything with
/// the service itself.
const FILE_SERVICE: Service = Service {
    name: "files",
    file: FILES,
    // Most of it is for the contents of files, about 16 MB.
    frames: 11000,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(6000),
        Extra::OwnEndpoint,
        Extra::File("files.tar"),
        Extra::File("usr.list"),
    ],
    ..NAME_SERVER
};

const DISK: &[u8] = include_bytes!(env!("PROGRAM_DISK"));

/// The driver of the virtual machine's disk. It's trusted with everything, see
/// [`Extra::Dma`].
const DISK_DRIVER: Service = Service {
    name: "disk",
    file: DISK,
    frames: 640,
    extras: &[
        Extra::Virtio(virtio::kind::DISK, 0),
        Extra::Dma,
        Extra::OwnSpace,
        Extra::Memory(400),
    ],
    keep: Keep::AnsweringSlowly,
    ..NAME_SERVER
};

/// That of the second disk.
const SECOND_DISK_DRIVER: Service = Service {
    name: "disk-2",
    extras: &[
        Extra::Virtio(virtio::kind::DISK, 1),
        Extra::Dma,
        Extra::OwnSpace,
        Extra::Memory(400),
    ],
    ..DISK_DRIVER
};

const UPDATES_PROGRAM: &[u8] = include_bytes!(env!("PROGRAM_UPDATES"));

/// Changes which versions of the system there are, if they're signed. It's always the last one
/// in a list, and only it may change the boot partition, see [`updated_by`].
const UPDATES_SERVICE: Service = Service {
    name: UPDATES,
    file: UPDATES_PROGRAM,
    frames: 600,
    urgency: urgency::BACKGROUND,
    uses: FILE_SERVICE_WITHOUT_POOL.uses,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::File("version"),
    ],
    // Looking at all of a version takes a while, and it answers nobody then.
    keep: Keep::Running,
    ..NAME_SERVER
};

/// For the command `system`.
const CALLS_UPDATES: Extra<'static> = Extra::Calls(UPDATES);

/// A driver that lets the service at that place in the list change the boot partition.
const fn updated_by(driver: Service, place: usize) -> Service {
    Service {
        argument: client_badge(place),
        ..driver
    }
}

/// Checks the places for [`updated_by`].
const fn check_updates(services: &[Service]) {
    let last = client_badge(services.len() - 1);
    let mut i = 0;
    while i < services.len() {
        if let [b'd', b'i', b's', b'k', ..] = services[i].name.as_bytes() {
            assert!(services[i].argument == last);
        }
        i += 1;
    }
    let name = services[services.len() - 1].name.as_bytes();
    assert!(name.len() == UPDATES.len() && name[0] == UPDATES.as_bytes()[0]);
}

/// The file service with `/var` on one disk and `/usr` on the other, as far as there are
/// any. It finds out by itself which is which.
const FILE_SERVICE_ON_DISKS: Service = Service {
    uses: &[
        FILE_SERVICE_WITHOUT_POOL.uses[0],
        FILE_SERVICE_WITHOUT_POOL.uses[1],
        FROM_POOL,
    ],
    extras: &[
        FILE_SERVICE.extras[0],
        FILE_SERVICE.extras[1],
        FILE_SERVICE.extras[2],
        FILE_SERVICE.extras[3],
        FILE_SERVICE.extras[4],
        FILE_SERVICE.extras[5],
        // For shared libraries, which are in memory only once.
        Extra::Pool,
    ],
    ..FILE_SERVICE_WITHOUT_POOL
};

/// For lists without [`MEMORY_SERVICE`]. Each program has its own copy of a library there.
const FILE_SERVICE_WITHOUT_POOL: Service = Service {
    uses: &[
        Use {
            role: "disk",
            provider: "disk",
        },
        Use {
            role: "disk-2",
            provider: "disk-2",
        },
    ],
    ..FILE_SERVICE_ON_DISK
};

/// The same with only one disk.
const FILE_SERVICE_ON_DISK: Service = Service {
    uses: &[Use {
        role: "disk",
        provider: "disk",
    }],
    keep: Keep::AnsweringSlowly,
    ..FILE_SERVICE
};

const NETCARD: &[u8] = include_bytes!(env!("PROGRAM_NETCARD"));

/// The driver of the virtual machine's network card. It's trusted with everything too,
/// so all it does is move packets.
const CARD_DRIVER: Service = Service {
    name: "netcard",
    file: NETCARD,
    frames: 96,
    uses: USES_NETWORK,
    extras: &[
        Extra::Virtio(virtio::kind::NETWORK, 0),
        Extra::VirtioInterrupt,
        Extra::Dma,
        Extra::OwnSpace,
        Extra::Memory(32),
        Extra::Drives("network"),
    ],
    ..NAME_SERVER
};

const NET: &[u8] = include_bytes!(env!("PROGRAM_NET"));

/// Who may reach what comes from [`Extra::Network`]. As with files, a program can't do
/// anything with the service itself.
const NETWORK_SERVICE: Service = Service {
    name: "net",
    file: NET,
    frames: 640,
    uses: &[FROM_POOL],
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        // Mostly for packets, and what it shares with programs.
        Extra::Memory(420),
        Extra::OwnEndpoint,
        // For what waits to be sent or read.
        Extra::Pool,
    ],
    ..NAME_SERVER
};

const USES_NETWORK: &[Use] = &[Use {
    role: "network",
    provider: "net",
}];

const NETWORK_USER: Service = Service {
    argument: 12,
    frames: 200,
    uses: USES_NETWORK,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(48),
        Extra::Network("internet"),
    ],
    ..DEMO_CLIENT
};

/// One program may use all of the internet, and another only one host.
pub const WITH_NETWORK: &[Service] = &[
    NAME_SERVER,
    NETWORK_SERVICE,
    CARD_DRIVER,
    NETWORK_USER,
    Service {
        name: "limited",
        argument: 13,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(48),
            Extra::Network("example.com:80"),
        ],
        ..NETWORK_USER
    },
    MEMORY_SERVICE,
];

/// The driver crashes when asked to.
pub const WITH_FRAGILE_NETWORK: &[Service] = &[
    NAME_SERVER,
    NETWORK_SERVICE,
    Service {
        argument: 1,
        ..CARD_DRIVER
    },
    Service {
        argument: 14,
        ..NETWORK_USER
    },
    MEMORY_SERVICE,
];

/// Pings the router, whatever that is.
pub const WITH_REAL_NETWORK: &[Service] = &[
    NAME_SERVER,
    NETWORK_SERVICE,
    CARD_DRIVER,
    Service {
        argument: 15,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(48),
            Extra::Network("*"),
        ],
        ..NETWORK_USER
    },
    MEMORY_SERVICE,
];

const SOUNDCARD: &[u8] = include_bytes!(env!("PROGRAM_SOUNDCARD"));

/// The driver of the virtual machine's sound card. It's trusted with everything too.
const SOUND_CARD_DRIVER: Service = Service {
    name: "soundcard",
    file: SOUNDCARD,
    frames: 96,
    urgency: urgency::HIGHEST,
    uses: USES_SOUND,
    extras: &[
        Extra::Virtio(virtio::kind::SOUND, 0),
        Extra::VirtioInterrupt,
        Extra::Dma,
        Extra::OwnSpace,
        Extra::Memory(32),
        Extra::Log,
        Extra::Drives("sound"),
    ],
    ..NAME_SERVER
};

const SOUND: &[u8] = include_bytes!(env!("PROGRAM_SOUND"));

/// Who may play comes from [`Extra::Sound`]. A program can't do anything with the
/// service itself.
const SOUND_SERVICE: Service = Service {
    name: "sound",
    file: SOUND,
    // Mostly for what waits to be played.
    frames: 208,
    urgency: urgency::HIGHEST,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(56),
        Extra::OwnEndpoint,
    ],
    ..NAME_SERVER
};

const USES_SOUND: &[Use] = &[Use {
    role: "sound",
    provider: "sound",
}];

const SOUND_USER: Service = Service {
    argument: 17,
    uses: USES_SOUND,
    extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(16), Extra::Sound],
    ..DEMO_CLIENT
};

/// Two programs play at the same time, and a third one isn't allowed to.
pub const WITH_SOUND: &[Service] = &[
    NAME_SERVER,
    SOUND_SERVICE,
    SOUND_CARD_DRIVER,
    SOUND_USER,
    Service {
        name: "second",
        argument: 18,
        ..SOUND_USER
    },
    Service {
        name: "silent",
        argument: 20,
        extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(16)],
        ..SOUND_USER
    },
];

/// The driver crashes after every second of sound, while two programs play for longer.
pub const WITH_FRAGILE_SOUND: &[Service] = &[
    NAME_SERVER,
    SOUND_SERVICE,
    Service {
        argument: 1,
        ..SOUND_CARD_DRIVER
    },
    SOUND_USER,
    Service {
        name: "second",
        argument: 18,
        ..SOUND_USER
    },
];

/// Two programs play while others use all CPU time.
pub const WITH_SOUND_AND_NO_TIME: &[Service] = &[
    NAME_SERVER,
    SOUND_SERVICE,
    SOUND_CARD_DRIVER,
    SOUND_USER,
    Service {
        name: "second",
        argument: 18,
        ..SOUND_USER
    },
    BUSY,
    Service {
        name: "busy-2",
        ..BUSY
    },
    Service {
        name: "busy-3",
        ..BUSY
    },
    Service {
        name: "busy-4",
        ..BUSY
    },
    Service {
        name: "busy-5",
        ..BUSY
    },
    Service {
        name: "busy-6",
        ..BUSY
    },
];

const BUSY: Service = Service {
    name: "busy",
    argument: 23,
    uses: USES_SOUND,
    extras: &[],
    ..DEMO_CLIENT
};

/// The computer has no sound card.
pub const WITHOUT_SOUND: &[Service] = &[
    NAME_SERVER,
    SOUND_SERVICE,
    SOUND_CARD_DRIVER,
    Service {
        argument: 19,
        ..SOUND_USER
    },
];

const USES_FILES: &[Use] = &[Use {
    role: "files",
    provider: "files",
}];

const USES_NETWORK_AND_FILES: &[Use] = &[
    Use {
        role: "network",
        provider: "net",
    },
    Use {
        role: "files",
        provider: "files",
    },
];

/// Two programs that see different files.
pub const WITH_FILES: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    Service {
        argument: 7,
        frames: 240,
        uses: USES_FILES,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(64),
            Extra::Directory("/usr", rights::READ),
            Extra::Directory("/etc", rights::READ | rights::WRITE),
            Extra::Directory("/var/tmp", rights::READ | rights::WRITE),
            Extra::Directory("/var/nothing", rights::READ),
        ],
        ..DEMO_CLIENT
    },
    Service {
        name: "reader",
        argument: 8,
        frames: 160,
        uses: USES_FILES,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(16),
            Extra::Directory("/etc", rights::READ),
        ],
        ..DEMO_CLIENT
    },
];

/// A program that leaves something in `/var`, and finds it after a restart.
pub const WITH_DISK: &[Service] = &[NAME_SERVER, DISK_DRIVER, FILE_SERVICE_ON_DISK, DISK_USER];

/// A program that writes to `/var` all the time.
pub const WITH_BUSY_DISK: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    Service {
        argument: 21,
        ..DISK_USER
    },
];

/// The file service of a user whose home is encrypted. It has only that, and the key for it
/// comes from the service with the accounts.
const HOME_SERVICE: Service = Service {
    name: "home",
    argument: 1,
    uses: &[FROM_FILES, FROM_ACCOUNTS],
    when: When::LoggedIn,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(6000),
        Extra::OwnEndpoint,
        Extra::Directory(CONTAINERS, READ_WRITE),
        Extra::HomeKey,
    ],
    keep: Keep::AnsweringSlowly,
    ..FILE_SERVICE
};

/// Where encrypted homes are, which are containers for the service above.
const CONTAINERS: &str = "/var/lib/homes";

const HOME_DEMO: &[u8] = include_bytes!(env!("PROGRAM_HOME-DEMO"));

/// The first user adds another one, who has an encrypted home, and logs out. This is what then
/// runs in that home.
const HOME_USER: Service = Service {
    name: "worker",
    file: HOME_DEMO,
    argument: 1,
    frames: 600,
    uses: &[FROM_FILES, FROM_ACCOUNTS],
    when: When::LoggedIn,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Directory("~", READ_WRITE),
        Extra::Directory("/var/tmp", READ_WRITE),
        Extra::Accounts,
    ],
    ..DEMO_CLIENT
};

/// Logs the other user in, if there is one.
const HOME_LOGIN: Service = Service {
    name: "login",
    argument: 0,
    when: When::LoggedOut,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::LogIn,
        Extra::Directory("/var/tmp", READ_WRITE),
    ],
    ..HOME_USER
};

/// A program that uses an encrypted home, and then logs out.
pub const WITH_ENCRYPTED_HOME: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    MEMORY_SERVICE,
    ACCOUNTS_SERVICE,
    HOME_SERVICE,
    HOME_LOGIN,
    HOME_USER,
    TPM_DRIVER,
];

/// The first user gets a password, and with that an encrypted home.
pub const WITH_MOVING_HOME: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    MEMORY_SERVICE,
    ACCOUNTS_SERVICE,
    HOME_SERVICE,
    Service {
        argument: 4,
        ..HOME_LOGIN
    },
    Service {
        argument: 3,
        ..HOME_USER
    },
    TPM_DRIVER,
];

/// The encrypted home can't start, because its service has too little memory.
pub const WITH_CRAMPED_HOME: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    MEMORY_SERVICE,
    ACCOUNTS_SERVICE,
    Service {
        frames: 6100,
        ..HOME_SERVICE
    },
    HOME_LOGIN,
    HOME_USER,
    TPM_DRIVER,
];

/// One that writes to it all the time.
pub const WITH_BUSY_HOME: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    MEMORY_SERVICE,
    ACCOUNTS_SERVICE,
    HOME_SERVICE,
    HOME_LOGIN,
    Service {
        argument: 2,
        ..HOME_USER
    },
    TPM_DRIVER,
];

/// The same as [`WITH_DISK`], but the driver crashes in the middle of a write.
pub const WITH_FRAGILE_DISK: &[Service] = &[
    NAME_SERVER,
    Service {
        argument: 1,
        ..DISK_DRIVER
    },
    FILE_SERVICE_ON_DISK,
    Service {
        argument: 10,
        ..DISK_USER
    },
];

const DISK_USER: Service = Service {
    argument: 9,
    frames: 240,
    uses: USES_FILES,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Directory(HOMES, rights::READ | rights::WRITE),
        Extra::Directory("/etc", rights::READ | rights::WRITE),
    ],
    ..DEMO_CLIENT
};

/// C code that uses files. Its program is only in the images of its own tests.
pub const C_FILES: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    Service {
        name: "ctests",
        loaded: Some("ctests"),
        argument: 5,
        frames: 3600,
        uses: USES_FILES,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(1024),
            Extra::Directory("/usr", rights::READ),
            Extra::Directory("/var/tmp", rights::READ | rights::WRITE),
        ],
        ..DEMO_CLIENT
    },
];

/// C code that finds the fonts and writes with them.
pub const C_FONTS: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    Service {
        name: "ctests",
        loaded: Some("ctests"),
        argument: 18,
        frames: 4600,
        uses: USES_FILES,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(2048),
            FONTS,
            FONT_SETTINGS,
        ],
        ..DEMO_CLIENT
    },
];

const C_PROGRAMS_SERVICE: Service = Service {
    name: "ctests",
    loaded: Some("ctests"),
    argument: 12,
    frames: 2800,
    uses: &[USES_FILES[0], FROM_POOL],
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::Pool,
        Extra::Directory("/usr", rights::READ),
        Extra::Directory("/var/tmp", rights::READ | rights::WRITE),
    ],
    ..DEMO_CLIENT
};

/// C code that starts the programs in `/usr/bin`.
pub const C_PROGRAMS: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    C_PROGRAMS_SERVICE,
    MEMORY_SERVICE,
];

/// The same with threads.
pub const C_PROGRAMS_WITH_THREADS: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    Service {
        argument: 13,
        ..C_PROGRAMS_SERVICE
    },
    MEMORY_SERVICE,
];

/// A program that tries out the pool.
pub const WITH_POOL: &[Service] = &[
    NAME_SERVER,
    Service {
        argument: 22,
        uses: &[FROM_POOL],
        extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(8), Extra::Pool],
        ..DEMO_CLIENT
    },
    MEMORY_SERVICE,
];

/// C code that uses more memory than there is.
pub const C_MEMORY: &[Service] = &[
    NAME_SERVER,
    Service {
        name: "ctests",
        loaded: Some("ctests"),
        argument: 19,
        frames: 2800,
        uses: &[FROM_POOL],
        extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(64), Extra::Pool],
        ..DEMO_CLIENT
    },
    MEMORY_SERVICE,
];

/// C code that reserves much more memory than there is, and uses some of it.
pub const C_LAZY: &[Service] = &[
    NAME_SERVER,
    Service {
        name: "ctests",
        loaded: Some("ctests"),
        argument: 30,
        frames: 2800,
        uses: &[FROM_POOL],
        extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(64), Extra::Pool],
        ..DEMO_CLIENT
    },
    MEMORY_SERVICE,
];

/// C code that touches a page that it closed.
pub const C_GUARD: &[Service] = &[
    NAME_SERVER,
    Service {
        name: "ctests",
        loaded: Some("ctests"),
        argument: 31,
        frames: 2800,
        uses: &[FROM_POOL],
        extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(64), Extra::Pool],
        ..DEMO_CLIENT
    },
    MEMORY_SERVICE,
];

/// The same with one of its own variables.
pub const C_OWN_GUARD: &[Service] = &[
    NAME_SERVER,
    Service {
        name: "ctests",
        loaded: Some("ctests"),
        argument: 32,
        frames: 2800,
        uses: &[FROM_POOL],
        extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(64), Extra::Pool],
        ..DEMO_CLIENT
    },
    MEMORY_SERVICE,
];

pub const C_CODE_GUARD: &[Service] = &[
    NAME_SERVER,
    Service {
        name: "ctests",
        loaded: Some("ctests"),
        argument: 33,
        frames: 2800,
        uses: &[FROM_POOL],
        extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(64), Extra::Pool],
        ..DEMO_CLIENT
    },
    MEMORY_SERVICE,
];

pub const C_TRAP: &[Service] = &[
    NAME_SERVER,
    Service {
        name: "ctests",
        loaded: Some("ctests"),
        argument: 34,
        frames: 2800,
        uses: &[FROM_POOL],
        extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(64), Extra::Pool],
        ..DEMO_CLIENT
    },
    MEMORY_SERVICE,
];

/// The C library's tests, with the internet.
pub const C_NETWORK: &[Service] = &[
    NAME_SERVER,
    NETWORK_SERVICE,
    CARD_DRIVER,
    DISK_DRIVER,
    FILE_SERVICE_ON_DISK,
    Service {
        name: "ctests",
        loaded: Some("ctests"),
        argument: 9,
        frames: 4600,
        uses: USES_NETWORK_AND_FILES,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(2048),
            Extra::Network("internet"),
            Extra::Directory("/etc/certificates", rights::READ),
        ],
        ..NETWORK_USER
    },
    MEMORY_SERVICE,
];

/// Says which version of `/usr` this is.
pub const WITH_VERSIONS: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_WITHOUT_POOL,
    Service {
        argument: 16,
        frames: 240,
        uses: USES_FILES,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(64),
            Extra::Directory("/usr", rights::READ),
        ],
        ..DEMO_CLIENT
    },
];

/// Measures how fast both disks are.
pub const WITH_SPEED: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_WITHOUT_POOL,
    Service {
        argument: 24,
        frames: 320,
        uses: USES_FILES,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(64),
            Extra::Directory("/usr", rights::READ),
            Extra::Directory("/var/tmp", READ_WRITE),
        ],
        ..DEMO_CLIENT
    },
];

/// Something on the disk with `/usr` is damaged.
pub const WITH_DAMAGE: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_WITHOUT_POOL,
    Service {
        argument: 11,
        frames: 240,
        uses: USES_FILES,
        extras: &[
            Extra::Log,
            Extra::OwnSpace,
            Extra::Memory(64),
            Extra::Directory("/usr", rights::READ),
        ],
        ..DEMO_CLIENT
    },
];

/// These two wait for each other.
pub const CIRCLE: &[Service] = &[
    NAME_SERVER,
    Service {
        name: "chicken",
        uses: &[Use {
            role: "egg",
            provider: "egg",
        }],
        ..ADDER_SERVICE
    },
    Service {
        name: "egg",
        uses: &[Use {
            role: "chicken",
            provider: "chicken",
        }],
        ..ADDER_SERVICE
    },
];

/// The adder hangs when asked to, and "front" then waits for it.
pub const HANGS: &[Service] = &[
    NAME_SERVER,
    Service {
        name: "front",
        argument: 1,
        uses: &[Use {
            role: "adder",
            provider: "adder",
        }],
        ..ADDER_SERVICE
    },
    ADDER_SERVICE,
    Service {
        argument: 5,
        uses: &[Use {
            role: "adder",
            provider: "front",
        }],
        ..DEMO_CLIENT
    },
];
