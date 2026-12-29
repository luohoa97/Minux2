//! The service list: which programs run, and what each may use.

use abi::rights;
use rt::{screen::Flipper, start::DESKTOP_MEMORY};

/// Something init gives a program directly.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    /// The kernel's log.
    Log,
    /// I/O ports, first and last.
    Ports(u16, u16),
    /// An interrupt line.
    Interrupt(u16),
    /// The screen.
    Screen,
    /// Its own address space, to map memory.
    OwnSpace,
    /// Untyped memory of its own, in frames.
    Memory(u64),
    /// The same, for the programs that it starts.
    ProgramMemory(u64),
    /// A file that was loaded with the kernel, only to read. Without that file, the
    /// program gets a capability that can't do anything, so that the ones after it
    /// stay in place.
    File(&'static str),
    /// A directory by its absolute path, or a file, and the [`abi::rights`] to read
    /// or write there. The program must use the role "files". If it doesn't exist,
    /// this is like a missing [`Self::File`], but if the program may write there, the
    /// directory gets made.
    Directory(&'static str, u8),
    /// Every program that was loaded with the kernel, with the files that those
    /// need, only to read.
    Programs,
    /// The list of services and how they are, only to read.
    Services,
    /// The registers of a virtio device of a [`virtio::kind`]. The number says how many
    /// of that kind come before it. The start page says where they are. Without that device, this is like a missing
    /// [`Self::File`]. Only one program may have it.
    Virtio(u16, u8),
    /// The interrupt line of that device. If there is none, or another service's device
    /// shares it, this is like a missing [`Self::File`].
    VirtioInterrupt,
    /// Some of the internet, by the [rules](rt::network#rules) for that. The program
    /// must use the role "network".
    Network(&'static str),
    /// Lets the program play sound. It must use the role "sound".
    Sound,
    /// Lets the program introduce those that it starts to the picker, so that they can ask
    /// the user for a file. It must use the role "picker".
    Picker,
    /// Lets the program itself ask the user for a file, like a line `picker` in a file of
    /// needs. It must use the role "picker".
    AskForFiles,
    /// Lets the program open windows, as if a shell had started it: it finds the compositor
    /// on its start page, and never says that it's ready. It must use the role
    /// "compositor".
    Window,
    /// Lets the program find out where its memory is, to tell a device. The device can
    /// use any memory, so this program is as trusted as the kernel.
    Dma,
    /// The endpoint where others call it. With this it can make copies that tell
    /// callers apart, and hand them out.
    OwnEndpoint,
    /// A notification that makes init start the first of these services that doesn't run.
    /// A program can have several, but no two may begin with the same service.
    Opener(&'static [&'static str]),
}

/// Lets a program find another one.
#[derive(Clone, Copy)]
pub struct Use {
    /// What the program calls it. This is a role such as "display".
    pub role: &'static str,
    /// The service that plays the role. Only this list decides which.
    pub provider: &'static str,
}

pub struct Service {
    pub name: &'static str,
    pub file: &'static [u8],
    /// If the program was loaded with the kernel, what it's called there. Then
    /// `file` doesn't count.
    pub loaded: Option<&'static str>,
    pub argument: u64,
    /// Everything it has comes from this many frames, its extra memory included.
    pub frames: u64,
    /// It starts once all of these are ready.
    pub uses: &'static [Use],
    /// Whether it may pass those on to programs that it starts itself.
    pub shares: bool,
    /// Environment variables. They are only settings.
    pub environment: &'static [(&'static str, &'static str)],
    /// Handles from [`rt::service::EXTRAS`] on, in this order.
    pub extras: &'static [Extra],
    pub keep: Keep,
    /// Whether the programs that use it end when it does, because the next one knows
    /// nothing about them. If it ends on purpose, those that run once have finished.
    pub takes_users_along: bool,
}

/// What init does when a program ends.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    /// Nothing. It runs once.
    Once,
    /// Starts it again.
    Running,
    /// Starts it again, and also if it stops answering calls.
    Answering,
    /// The same, but it may take longer, because it waits for a disk.
    AnsweringSlowly,
    /// For what someone opens and closes. It starts when a program with [`Extra::Opener`]
    /// asks, together with those like it that use it. Once one of them ends, the others
    /// do too, and all stay stopped.
    WhenAsked,
}

const NAMES: &[u8] = include_bytes!(env!("PROGRAM_NAMES"));
const SERIAL: &[u8] = include_bytes!(env!("PROGRAM_SERIAL"));
const ADDER: &[u8] = include_bytes!(env!("PROGRAM_ADDER"));
const DEMO: &[u8] = include_bytes!(env!("PROGRAM_DEMO"));

/// The first must be the name server, since every other program uses it.
const NAME_SERVER: Service = Service {
    name: "names",
    file: NAMES,
    loaded: None,
    argument: 0,
    frames: 64,
    uses: &[],
    shares: false,
    environment: &[],
    extras: &[],
    keep: Keep::Answering,
    takes_users_along: false,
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
    frames: 96,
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
    ..NAME_SERVER
};

const SHELL: &[u8] = include_bytes!(env!("PROGRAM_SHELL"));

/// People type the hosts that programs may reach, so the shell itself has all.
const fn online_shell_extras(program_frames: u64) -> [Extra; 10] {
    let [a, b, c, d, e, f, g, h, i] = shell_extras_with_files(program_frames);
    [a, b, c, d, e, f, g, h, i, Extra::Network("*")]
}

const fn shell_extras(program_frames: u64) -> [Extra; 5] {
    [
        Extra::OwnSpace,
        Extra::Memory(64),
        Extra::ProgramMemory(program_frames),
        Extra::Services,
        Extra::Programs,
    ]
}

/// The same with sound, for a desktop.
const fn desktop_shell_extras(program_frames: u64) -> [Extra; 11] {
    let [a, b, c, d, e, f, g, h, i, j] = online_shell_extras(program_frames);
    [a, b, c, d, e, f, g, h, i, j, Extra::Sound]
}

const READ_WRITE: u8 = rights::READ | rights::WRITE;

/// Everything but `/var` belongs to the system. Settings change with another image.
const fn shell_extras_with_files(program_frames: u64) -> [Extra; 9] {
    let [a, b, c, d, e] = shell_extras(program_frames);
    [
        a,
        b,
        c,
        d,
        e,
        Extra::Directory("/usr", rights::READ),
        Extra::Directory("/etc", rights::READ),
        Extra::Directory("/var/users", READ_WRITE),
        Extra::Directory("/var/tmp", READ_WRITE),
    ]
}

/// The shell makes the second one if it's missing, and starts there.
const SHELL_ENVIRONMENT: &[(&str, &str)] = &[("PROMPT", "sh> "), ("HOME", "/var/users/me")];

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

const USES_TERMINAL: &[Use] = &[Use {
    role: "console",
    provider: "terminal",
}];

const SHELL_PROGRAM: Service = Service {
    name: "shell",
    file: SHELL,
    loaded: None,
    argument: 0,
    frames: 1650,
    uses: USES_TERMINAL,
    shares: true,
    environment: &[("PROMPT", "sh> ")],
    extras: &shell_extras(1400),
    keep: Keep::Running,
    takes_users_along: false,
};

const EASTON: &[u8] = include_bytes!(env!("PROGRAM_EASTON"));

/// The compositor. Another one could take its place here.
const COMPOSITOR: Service = Service {
    name: "easton",
    file: EASTON,
    // The second service calls with this badge, and is the input driver.
    argument: crate::client_badge(1),
    // Room for the windows of eight programs, 1024 frames each.
    frames: 8510,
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

/// Its programs can open windows. The shell itself has no use for that.
const WINDOWED_SHELL: Service = Service {
    uses: &[
        Use {
            role: "console",
            provider: "terminal",
        },
        Use {
            role: "compositor",
            provider: "easton",
        },
    ],
    ..SHELL_PROGRAM
};

/// The same, with enough memory for Doom.
const SHELL_WITH_DOOM: Service = Service {
    frames: 5750,
    extras: &shell_extras(5500),
    ..WINDOWED_SHELL
};

/// The same with internet and files, for its programs.
const ONLINE_SHELL: Service = Service {
    uses: &[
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
        Use {
            role: "files",
            provider: "files",
        },
    ],
    environment: SHELL_ENVIRONMENT,
    extras: &desktop_shell_extras(5500),
    ..SHELL_WITH_DOOM
};

/// What people get.
pub const DESKTOP: &[Service] = &[
    NAME_SERVER,
    INPUT_DRIVER,
    COMPOSITOR,
    TERMINAL_WINDOW,
    EASTON_FISH,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    CARD_DRIVER,
    NETWORK_SERVICE,
    SOUND_CARD_DRIVER,
    SOUND_SERVICE,
];

/// The same, but it ends with the shell.
pub const DESKTOP_ONCE: &[Service] = &[
    NAME_SERVER,
    INPUT_DRIVER,
    COMPOSITOR,
    TERMINAL_WINDOW,
    Service {
        keep: Keep::Once,
        uses: &[
            Use {
                role: "console",
                provider: "terminal",
            },
            Use {
                role: "compositor",
                provider: "easton",
            },
            Use {
                role: "files",
                provider: "files",
            },
        ],
        environment: SHELL_ENVIRONMENT,
        extras: &shell_extras_with_files(5500),
        ..SHELL_WITH_DOOM
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
];

/// That without Doom.
pub const ONE_WINDOW: &[Service] = &[
    NAME_SERVER,
    INPUT_DRIVER,
    COMPOSITOR,
    TERMINAL_WINDOW,
    Service {
        keep: Keep::Once,
        ..WINDOWED_SHELL
    },
];

/// One shell that comes back, and one that ends all this. The second waits for the
/// first, so that their windows always open in the same order.
pub const TWO_SHELLS: &[Service] = &[
    NAME_SERVER,
    INPUT_DRIVER,
    COMPOSITOR,
    TERMINAL_WINDOW,
    WINDOWED_SHELL,
    Service {
        name: "second",
        uses: &[
            Use {
                role: "compositor",
                provider: "easton",
            },
            Use {
                role: "first",
                provider: "shell",
            },
        ],
        ..TERMINAL_WINDOW
    },
    Service {
        name: "other",
        uses: &[
            Use {
                role: "console",
                provider: "second",
            },
            Use {
                role: "compositor",
                provider: "easton",
            },
        ],
        keep: Keep::Once,
        ..WINDOWED_SHELL
    },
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
    argument: crate::client_badge(1) | crate::client_badge(3) << 32,
    frames: 14700,
    uses: &[FROM_FILES],
    // It makes a path from this, but there is no such directory.
    environment: &[("XDG_RUNTIME_DIR", "/var/run")],
    extras: &[
        Extra::Screen,
        Extra::OwnSpace,
        // Of this, 8232 frames are for eight programs, and 3121 for the panel.
        Extra::Memory(13900),
        Extra::OwnEndpoint,
        Extra::Ports(Flipper::PORTS.0, Flipper::PORTS.1),
        Extra::Log,
        WESTON_SETTINGS,
    ],
    ..NAME_SERVER
};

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
    // Room for a picture of 2560x1440 pixels as the background.
    frames: 7300,
    uses: &[USES_WESTON[0], FROM_FILES],
    // Any directory would do, since a program can't choose its compositor.
    environment: &[("XDG_RUNTIME_DIR", "/var/run")],
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(6000),
        Extra::Log,
        WESTON_SETTINGS,
        Extra::Directory("/usr/share/backgrounds", rights::READ),
        Extra::Opener(TERMINALS),
        FONTS,
        FONT_SETTINGS,
    ],
    keep: Keep::Running,
    ..NAME_SERVER
};

/// That with a button for the browser. Without this, the button does nothing.
const fn online_panel_extras(terminals: &'static [&'static str]) -> [Extra; 9] {
    [
        Extra::OwnSpace,
        Extra::Memory(6000),
        Extra::Log,
        WESTON_SETTINGS,
        Extra::Directory("/usr/share/backgrounds", rights::READ),
        Extra::Opener(terminals),
        FONTS,
        FONT_SETTINGS,
        Extra::Opener(&[BROWSER.name]),
    ]
}

/// The browser that the panel opens. It gets what `user/netsurf/netsurf.needs` says and no
/// more, as from a shell, so a change there belongs here too.
const BROWSER: Service = Service {
    name: "browser",
    file: &[],
    loaded: Some("netsurf"),
    argument: 0,
    frames: DESKTOP_MEMORY,
    uses: &[
        USES_WESTON[0],
        FROM_FILES,
        Use {
            role: "network",
            provider: "net",
        },
        Use {
            role: "picker",
            provider: "picker",
        },
    ],
    environment: &[("HOME", "/var/users/me"), ("LANG", "C.UTF-8")],
    extras: &[
        Extra::Window,
        Extra::AskForFiles,
        Extra::OwnSpace,
        Extra::Memory(32768),
        Extra::Network("internet"),
        Extra::Directory("/usr/share/netsurf", rights::READ),
        Extra::Directory("/usr/share/certificates", rights::READ),
        Extra::Directory("/etc/certificates", rights::READ),
        Extra::Directory("/var/users/me/.netsurf", READ_WRITE),
    ],
    keep: Keep::WhenAsked,
    ..NAME_SERVER
};

const WESTON_TERMINAL: Service = Service {
    file: &[],
    loaded: Some("weston-terminal"),
    argument: 0,
    // The picture of a window as large as the screen takes a thousand, and while
    // someone changes its size, there are several.
    frames: 9500,
    uses: &[USES_WESTON[0], FROM_FILES],
    environment: WESTON_PANEL.environment,
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(8000),
        Extra::OwnEndpoint,
        Extra::Log,
        WESTON_SETTINGS,
        FONTS,
        FONT_SETTINGS,
    ],
    ..TERMINAL_WINDOW
};

/// Asks the user where to save something, for programs that must not see their files. It
/// only has a window while it asks.
const PICKER: Service = Service {
    name: "picker",
    file: &[],
    loaded: Some("picker"),
    argument: 0,
    frames: 5100,
    uses: &[USES_WESTON[0], FROM_FILES],
    environment: &[("XDG_RUNTIME_DIR", "/var/run"), ("HOME", "/var/users/me")],
    extras: &[
        Extra::OwnSpace,
        Extra::Memory(3600),
        Extra::OwnEndpoint,
        Extra::Log,
        Extra::Directory("/var/users", READ_WRITE),
        FONTS,
        FONT_SETTINGS,
    ],
    keep: Keep::AnsweringSlowly,
    ..NAME_SERVER
};

/// What the shell in a terminal of Weston uses.
macro_rules! uses_terminal {
    ($terminal:literal $(, $role:literal: $provider:literal)*) => {
        &[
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

const WESTON_SHELL: Service = Service {
    uses: uses_terminal!("terminal"),
    environment: SHELL_ENVIRONMENT,
    extras: &shell_extras_with_files(5500),
    ..SHELL_WITH_DOOM
};

/// That with internet too, and enough memory for a browser.
const ONLINE_WESTON_SHELL: Service = Service {
    uses: uses_terminal!("terminal", "network": "net", "sound": "sound", "picker": "picker"),
    environment: SHELL_ENVIRONMENT,
    frames: DESKTOP_MEMORY + 300,
    extras: &desktop_shell_extras(DESKTOP_MEMORY),
    ..SHELL_WITH_DOOM
};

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

const fn labwc_extras(opens: &'static [&'static str]) -> [Extra; 10] {
    [
        Extra::Screen,
        Extra::OwnSpace,
        Extra::Memory(16000),
        Extra::OwnEndpoint,
        Extra::Ports(Flipper::PORTS.0, Flipper::PORTS.1),
        Extra::Log,
        Extra::Directory("/etc/xdg/labwc", rights::READ),
        Extra::Opener(opens),
        FONTS,
        FONT_SETTINGS,
    ]
}

/// labwc, which can take Weston's place. Its program is only in the images that use it.
const LABWC: Service = Service {
    loaded: Some("labwc"),
    argument: labwc_argument(1, &[]),
    // Newer compilers make its program larger.
    frames: 18800,
    uses: &[FROM_FILES],
    environment: &[
        ("XDG_RUNTIME_DIR", "/var/run"),
        // There is no graphics card, so it doesn't have to look for one.
        ("WLR_RENDERER", "pixman"),
    ],
    extras: &labwc_extras(TERMINALS),
    ..WESTON
};

/// The terminals that the panel can open, each with a fish that waits for it. All have
/// their memory from the start.
const TERMINALS: &[&str] = &["terminal", "terminal-2", "terminal-3", "terminal-4"];

/// Not the first one.
const MORE_TERMINAL: Service = Service {
    name: TERMINALS[1],
    keep: Keep::WhenAsked,
    ..WESTON_TERMINAL
};

/// What people get, with Weston instead of Easton. It starts without any window.
pub const WESTON_DESKTOP: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    WESTON,
    Service {
        extras: &online_panel_extras(TERMINALS),
        ..WESTON_PANEL
    },
    Service {
        keep: Keep::WhenAsked,
        ..WESTON_TERMINAL
    },
    Service {
        keep: Keep::WhenAsked,
        ..WESTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    CARD_DRIVER,
    NETWORK_SERVICE,
    SOUND_CARD_DRIVER,
    SOUND_SERVICE,
    Service {
        name: "terminal-2",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-2",
        uses: uses_terminal!("terminal-2", "network": "net", "sound": "sound", "picker": "picker"),
        keep: Keep::WhenAsked,
        ..WESTON_FISH
    },
    Service {
        name: "terminal-3",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-3",
        uses: uses_terminal!("terminal-3", "network": "net", "sound": "sound", "picker": "picker"),
        keep: Keep::WhenAsked,
        ..WESTON_FISH
    },
    Service {
        name: "terminal-4",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-4",
        uses: uses_terminal!("terminal-4", "network": "net", "sound": "sound", "picker": "picker"),
        keep: Keep::WhenAsked,
        ..WESTON_FISH
    },
    PICKER,
    BROWSER,
];

/// The same with labwc. A right click opens a menu for terminals.
pub const LABWC_DESKTOP: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    LABWC,
    Service {
        keep: Keep::WhenAsked,
        ..WESTON_TERMINAL
    },
    Service {
        keep: Keep::WhenAsked,
        ..WESTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    CARD_DRIVER,
    NETWORK_SERVICE,
    SOUND_CARD_DRIVER,
    SOUND_SERVICE,
    Service {
        name: "terminal-2",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-2",
        uses: uses_terminal!("terminal-2", "network": "net", "sound": "sound", "picker": "picker"),
        keep: Keep::WhenAsked,
        ..WESTON_FISH
    },
    Service {
        name: "terminal-3",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-3",
        uses: uses_terminal!("terminal-3", "network": "net", "sound": "sound", "picker": "picker"),
        keep: Keep::WhenAsked,
        ..WESTON_FISH
    },
    Service {
        name: "terminal-4",
        ..MORE_TERMINAL
    },
    Service {
        name: "fish-4",
        uses: uses_terminal!("terminal-4", "network": "net", "sound": "sound", "picker": "picker"),
        keep: Keep::WhenAsked,
        ..WESTON_FISH
    },
    PICKER,
];

/// The same, but it ends with fish, and has only one.
pub const ONLINE_WESTON_ONCE: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    WESTON,
    Service {
        // That one always runs, so nothing opens another.
        extras: &online_panel_extras(&[WESTON_TERMINAL.name]),
        ..WESTON_PANEL
    },
    WESTON_TERMINAL,
    Service {
        keep: Keep::Once,
        ..WESTON_FISH
    },
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
    CARD_DRIVER,
    NETWORK_SERVICE,
    SOUND_CARD_DRIVER,
    SOUND_SERVICE,
    PICKER,
    BROWSER,
];

/// That without internet, and with more terminals.
pub const WESTON_ONCE: &[Service] = &[
    NAME_SERVER,
    WESTON_INPUT_DRIVER,
    WESTON,
    WESTON_PANEL,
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
];

/// That of one shell, but the compositor crashes when someone presses F12.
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
        ..WINDOWED_SHELL
    },
];

const SHELL_ONCE: Service = Service {
    keep: Keep::Once,
    ..SHELL_PROGRAM
};

/// Without windows: the terminal has the whole screen.
pub const CONSOLE: &[Service] = &[
    NAME_SERVER,
    KEYBOARD_DRIVER,
    TERMINAL_SCREEN,
    CONSOLE_FISH,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
];

/// The same, but it ends with the shell.
pub const ONE_SHELL: &[Service] = &[NAME_SERVER, KEYBOARD_DRIVER, TERMINAL_SCREEN, SHELL_ONCE];

const USES_SERIAL: &[Use] = &[Use {
    role: "console",
    provider: "serial",
}];

const ONLINE_SERIAL_SHELL: Service = Service {
    uses: &[
        Use {
            role: "console",
            provider: "serial",
        },
        Use {
            role: "network",
            provider: "net",
        },
        Use {
            role: "files",
            provider: "files",
        },
    ],
    environment: SHELL_ENVIRONMENT,
    // Checking certificates takes some memory.
    frames: 2750,
    extras: &online_shell_extras(2500),
    ..SHELL_PROGRAM
};

const fn fish_extras(memory: u64, program_frames: u64) -> [Extra; 8] {
    let [a, b, c, d, e, f, g] = fish_extras_offline(memory, program_frames);
    [a, b, c, d, e, f, g, Extra::Network("*")]
}

/// The same with sound, for a desktop.
const fn desktop_fish_extras(memory: u64, program_frames: u64) -> [Extra; 9] {
    let [a, b, c, d, e, f, g, h] = fish_extras(memory, program_frames);
    [a, b, c, d, e, f, g, h, Extra::Sound]
}

/// The commands of the system, and a place for files.
const fn fish_extras_offline(memory: u64, program_frames: u64) -> [Extra; 7] {
    [
        Extra::OwnSpace,
        Extra::Memory(memory),
        Extra::ProgramMemory(program_frames),
        Extra::Directory("/usr", rights::READ),
        Extra::Directory("/etc", rights::READ),
        Extra::Directory("/var/users", READ_WRITE),
        Extra::Directory("/var/tmp", READ_WRITE),
    ]
}

const FISH_ENVIRONMENT: &[(&str, &str)] = &[
    ("HOME", "/var/users/me"),
    ("USER", "me"),
    ("PATH", "/usr/bin"),
    ("PWD", "/var/users/me"),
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
    environment: FISH_ENVIRONMENT,
    frames: 17500,
    extras: &fish_extras(10000, 4500),
    ..ONLINE_SERIAL_SHELL
};

const EASTON_FISH: Service = Service {
    uses: ONLINE_SHELL.uses,
    // With room for Doom.
    frames: 18500,
    extras: &desktop_fish_extras(10000, 5500),
    ..SERIAL_FISH
};

/// The same with a picker, for a desktop with a browser.
const fn weston_fish_extras(memory: u64, program_frames: u64) -> [Extra; 10] {
    let [a, b, c, d, e, f, g, h, i] = desktop_fish_extras(memory, program_frames);
    [a, b, c, d, e, f, g, h, i, Extra::Picker]
}

/// This has enough memory for a browser, so it also says which one opens links.
const WESTON_FISH: Service = Service {
    uses: ONLINE_WESTON_SHELL.uses,
    environment: &fish_environment_with(("BROWSER", "netsurf")),
    frames: DESKTOP_MEMORY + 13000,
    extras: &weston_fish_extras(10000, DESKTOP_MEMORY),
    ..EASTON_FISH
};

/// Without internet, sound and a browser.
const OFFLINE_WESTON_FISH: Service = Service {
    uses: WESTON_SHELL.uses,
    environment: FISH_ENVIRONMENT,
    frames: 18500,
    extras: &fish_extras_offline(10000, 5500),
    ..WESTON_FISH
};

/// Without internet.
const CONSOLE_FISH: Service = Service {
    uses: &[
        Use {
            role: "console",
            provider: "terminal",
        },
        Use {
            role: "files",
            provider: "files",
        },
    ],
    extras: &fish_extras_offline(10000, 4500),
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
    CARD_DRIVER,
    NETWORK_SERVICE,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
];

/// Without any screen: the shell is at the serial port.
pub const HEADLESS: &[Service] = &[
    NAME_SERVER,
    TERMINAL_SERIAL,
    SERIAL_FISH,
    CARD_DRIVER,
    NETWORK_SERVICE,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
];

/// The same, but it ends with the shell.
pub const ONLINE_ONCE: &[Service] = &[
    NAME_SERVER,
    TERMINAL_SERIAL,
    Service {
        keep: Keep::Once,
        ..ONLINE_SERIAL_SHELL
    },
    CARD_DRIVER,
    NETWORK_SERVICE,
    FILE_SERVICE,
];

/// That without a network.
pub const HEADLESS_ONCE: &[Service] = &[
    NAME_SERVER,
    TERMINAL_SERIAL,
    Service {
        uses: USES_SERIAL,
        ..SHELL_ONCE
    },
];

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
    frames: 6000,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(4900),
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
    frames: 96,
    extras: &[
        Extra::Virtio(virtio::kind::DISK, 0),
        Extra::Dma,
        Extra::OwnSpace,
        Extra::Memory(16),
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
        Extra::Memory(16),
    ],
    ..DISK_DRIVER
};

/// The file service with `/var` on one disk and `/usr` on the other, as far as there are
/// any. It finds out by itself which is which.
const FILE_SERVICE_ON_DISKS: Service = Service {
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
    frames: 128,
    extras: &[
        Extra::Virtio(virtio::kind::NETWORK, 0),
        Extra::VirtioInterrupt,
        Extra::Dma,
        Extra::OwnSpace,
        Extra::Memory(64),
    ],
    ..NAME_SERVER
};

const NET: &[u8] = include_bytes!(env!("PROGRAM_NET"));

/// Who may reach what comes from [`Extra::Network`]. As with files, a program can't do
/// anything with the service itself.
const NETWORK_SERVICE: Service = Service {
    name: "net",
    file: NET,
    // Mostly for what waits to be sent or read.
    frames: 2300,
    uses: &[Use {
        role: "card",
        provider: "netcard",
    }],
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(200),
        Extra::OwnEndpoint,
    ],
    ..NAME_SERVER
};

const USES_NETWORK: &[Use] = &[Use {
    role: "network",
    provider: "net",
}];

const NETWORK_USER: Service = Service {
    argument: 12,
    frames: 160,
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
    CARD_DRIVER,
    NETWORK_SERVICE,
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
];

/// The driver crashes when asked to.
pub const WITH_FRAGILE_NETWORK: &[Service] = &[
    NAME_SERVER,
    Service {
        argument: 1,
        ..CARD_DRIVER
    },
    NETWORK_SERVICE,
    Service {
        argument: 14,
        ..NETWORK_USER
    },
];

/// Pings the router, whatever that is.
pub const WITH_REAL_NETWORK: &[Service] = &[
    NAME_SERVER,
    CARD_DRIVER,
    NETWORK_SERVICE,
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
];

const SOUNDCARD: &[u8] = include_bytes!(env!("PROGRAM_SOUNDCARD"));

/// The driver of the virtual machine's sound card. It's trusted with everything too.
const SOUND_CARD_DRIVER: Service = Service {
    name: "soundcard",
    file: SOUNDCARD,
    frames: 96,
    extras: &[
        Extra::Virtio(virtio::kind::SOUND, 0),
        Extra::VirtioInterrupt,
        Extra::Dma,
        Extra::OwnSpace,
        Extra::Memory(32),
        Extra::Log,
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
    frames: 200,
    uses: &[Use {
        role: "card",
        provider: "soundcard",
    }],
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(48),
        Extra::OwnEndpoint,
    ],
    ..NAME_SERVER
};

const SOUND_USER: Service = Service {
    argument: 17,
    uses: &[Use {
        role: "sound",
        provider: "sound",
    }],
    extras: &[Extra::Log, Extra::OwnSpace, Extra::Memory(16), Extra::Sound],
    ..DEMO_CLIENT
};

/// Two programs play at the same time, and a third one isn't allowed to.
pub const WITH_SOUND: &[Service] = &[
    NAME_SERVER,
    SOUND_CARD_DRIVER,
    SOUND_SERVICE,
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

/// The computer has no sound card.
pub const WITHOUT_SOUND: &[Service] = &[
    NAME_SERVER,
    SOUND_CARD_DRIVER,
    SOUND_SERVICE,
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
        frames: 128,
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
        Extra::Directory("/var/users", rights::READ | rights::WRITE),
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
    frames: 9300,
    uses: USES_FILES,
    extras: &[
        Extra::Log,
        Extra::OwnSpace,
        Extra::Memory(2048),
        // Enough for three that run at once.
        Extra::ProgramMemory(4500),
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
];

/// The C library's tests, with the internet.
pub const C_NETWORK: &[Service] = &[
    NAME_SERVER,
    CARD_DRIVER,
    NETWORK_SERVICE,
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
];

/// Says which version of `/usr` this is.
pub const WITH_VERSIONS: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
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

/// Something on the disk with `/usr` is damaged.
pub const WITH_DAMAGE: &[Service] = &[
    NAME_SERVER,
    DISK_DRIVER,
    SECOND_DISK_DRIVER,
    FILE_SERVICE_ON_DISKS,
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
