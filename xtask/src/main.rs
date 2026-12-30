//! Host-side build, image, run and test commands. See the README.

mod bundle;
mod clang;
mod cli;
mod cxx;
mod disk;
mod distro;
mod doom;
mod fish;
mod gtk;
mod hatpak;
mod kde;
mod keys;
mod libraries;
mod lxqt;
mod network;
mod oci;
mod prebuilt;
mod programs;
mod qcow2;
mod qt;
mod recipes;
mod sound;
mod sysroot;
mod toolchain;
mod tpm;
mod updates;
mod versions;
mod zone;

use clap::Parser;
use cli::{Cli, Desktop, Mode, Prebuilt, Task, What};
use disk::Entry;
use distro::Distro;
use network::Wire;
use sha2::{Digest, Sha256};
use signed::Statement;
use start_page::Needs;
use std::{
    collections::{BTreeSet, HashMap},
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    iter,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command, ExitCode, Stdio},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zip::ZipArchive;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const LIMINE_VERSION: &str = "12.12.0";
const LIMINE_SHA256: &str = "c79f417dbda8f431c6907f1306da83205fe4200130d7d5011786d290e860ff40";

const BLOOD_VERSION: &str = "0.0.26";
const BLOOD_SHA256: &str = "48d8559540831112ae35d5699db990eec5176566eee8e3ac29505fd34e62c1e6";

/// Starts the services that show off Blood.
const BLOOD_OPTIONS: &str = "argument=5";

/// Starts the shell on the whole screen, without windows.
const CONSOLE_OPTIONS: &str = "argument=9";

/// Starts the desktop with Easton, our own compositor.
const EASTON_OPTIONS: &str = "argument=40";

/// Starts the image's own service list, or the desktop with Weston if it has none. That's
/// what people get.
const WESTON_OPTIONS: &str = "";

/// The same with labwc, which is going to be for LXQt.
const LABWC_OPTIONS: &str = "argument=43";

/// Starts the shell at the second serial port, without any screen.
const HEADLESS_OPTIONS: &str = "argument=21";

/// These are only for tests, and end with fish. The first has the whole screen.
const ONE_CONSOLE: &str = "exit argument=8";
/// Easton.
const ONE_DESKTOP: &str = "exit argument=12";
/// The same, but F12 crashes it.
const FRAGILE_DESKTOP: &str = "exit argument=11";
/// Easton with two terminals. The one on the left comes back.
const TWO_FISHES: &str = "exit argument=14";
/// At the serial port, with internet.
const ONE_SERIAL: &str = "exit argument=38";

/// How much memory people get, if they don't say.
const MEMORY: &str = "4G";
/// The same for tests of smaller systems.
const SMALLER_MEMORY: &str = "2G";
/// Less, so that tests notice when something needs a lot more than before.
const TEST_MEMORY: &str = "136M";
/// The time zone in tests, whatever this computer has. It's Sydney's.
const TEST_ZONE: &str = "AEST-10AEDT,M10.1.0,M4.1.0/3";
/// Weston and its panel keep several pictures as large as the screen.
/// Where there is a browser, fish has 128 MB for it.
const WESTON_MEMORY: &str = "1G";

/// How many CPUs people get, if their computer has that many.
const CORES: usize = 4;
/// The kernel leaves any others off.
const MAX_CORES: usize = 16;

const TEST_TIMEOUT: Duration = Duration::from_secs(30);
/// For tests with a lot to draw for an emulated CPU, or to load.
const SLOW_TIMEOUT: Duration = Duration::from_secs(90);
/// The same for programs with Qt. Several desktops at once share this computer.
const QT_TIMEOUT: Duration = Duration::from_secs(240);

/// QEMU's exit codes for the kernel's `qemu::ExitCode` values.
const SUCCESS: i32 = 33;
const FAILURE: i32 = 35;

/// Something a test does through QEMU while Minux runs.
#[derive(Clone, Copy, Debug)]
enum Step {
    /// Connects to the second serial port as a terminal, before anything there asks for it.
    Attach,
    /// Waits until the serial output contains this.
    Log(&'static str),
    /// Presses keys, by QEMU's names for them.
    Keys(&'static str),
    /// Waits until the screen shows this text.
    Screen(&'static str),
    /// The same for text in a window. Says where its first column and row are, in
    /// pixels.
    Window(usize, usize, &'static str),
    /// The same for text in Weston's terminal. Its small L looks like a large I, so this
    /// takes one for the other.
    Terminal(usize, usize, &'static str),
    /// The same for text in Konsole.
    Konsole(usize, usize, &'static str),
    /// Sends text to the second serial port.
    Type(&'static str),
    /// Waits until that port's output contains this.
    Serial(&'static str),
    /// Waits until it has the second text after the last time that it had the first.
    SerialAfter(&'static str, &'static str),
    /// Moves the mouse to the right and down.
    Move(i32, i32),
    /// Puts the mouse at a pixel. Only for tests with an absolute mouse.
    Point(u32, u32),
    /// Turns the mouse's wheel by so many clicks. That scrolls down.
    Wheel(i32),
    /// Presses the left mouse button, or lets it go.
    Button(bool),
    /// The same for the right one.
    RightButton(bool),
    /// Moves the mouse back and forth this many times, and looks at the screen each
    /// time. The shell's window must be alone there, and always whole.
    Shake(usize),
    /// Moves the mouse back and forth this many times, as fast as it goes. It ends where
    /// it was after a multiple of 8.
    Wiggle(usize),
    /// Puts the mouse at one place and then another, many times, and waits until it's there
    /// on the screen. Half of the times that takes must be below this, in milliseconds.
    Follow(u128),
    /// Waits until a pixel has this color.
    Pixel(usize, usize, u32),
    /// Waits until the screen has at least this many colors.
    Colors(usize),
    /// Waits for some milliseconds, for what can't be seen.
    Pause(u64),
    /// Changes the size of the window that shows the screen. [`Point`] goes on
    /// as if it still had 1280 by 800 pixels.
    Resize(u16, u16),
    /// Waits until the screen has this size.
    Size(usize, usize),
    /// Looks for the key of this user's encrypted home in all of the computer's memory, and for
    /// the password, which is the second. Says whether they must be there.
    Secrets(&'static str, &'static str, bool),
    /// Presses the computer's power button.
    PowerButton,
    /// Starts the computer again without telling Minux, like its reset button.
    Reset,
    /// Stops the virtual machine, like pulling the plug.
    Quit,
}
use Step::{
    Attach, Button, Colors, Follow, Keys, Konsole, Log, Move, Pause, Pixel, Point, PowerButton,
    Quit, Reset, Resize, RightButton, Screen, Secrets, Serial, SerialAfter, Shake, Size, Terminal,
    Type, Wheel, Wiggle, Window,
};

/// What a test's sound card has to play.
#[derive(Clone, Copy)]
enum Sound {
    /// There is no card.
    None,
    /// A tone on each side, with this many waves in a second.
    Tones([f64; 2]),
    /// One of Doom's sounds, by its name in the game's data.
    Doom(&'static str),
}

/// A graphics card in tests without a desktop.
#[derive(Clone, Copy, PartialEq)]
enum Gpu {
    /// Only the picture that the bootloader sets up, or whatever a desktop has.
    None,
    /// The card for virtual machines, which only shows pictures.
    Flat,
    /// The same, but it also draws on the GPU of this computer, or on something like it.
    Shared,
}

struct Test {
    name: &'static str,
    /// Kernel command line.
    options: &'static str,
    exit: i32,
    /// Serial output must contain all of these, in this order.
    output: &'static [&'static str],
    /// The same for the second port, which has a driver in userspace.
    second_output: &'static [&'static str],
    /// What to do while it runs.
    steps: &'static [Step],
    /// Whether QEMU says where the mouse is, as it does for people. Otherwise it
    /// says how far it moved, as a real PS/2 mouse does.
    absolute_mouse: bool,
    /// Whether a desktop has the graphics card for virtual machines, as it does for people.
    /// Otherwise there is only the picture that the bootloader sets up.
    graphics_card: bool,
    /// What the shell without a desktop can use for 3D.
    gpu: Gpu,
    /// How many CPUs it has.
    cores: usize,
    /// Whether `--cores` doesn't change that.
    fixed_cores: bool,
    /// Whether it uses this computer's CPU, if QEMU can. Only for [`SPEED`].
    fast: bool,
    /// Whether it has as much memory as with `cargo xtask run`.
    as_run: bool,
    /// Whether the computer starts again when it's told to. Otherwise QEMU ends.
    reboots: bool,
    /// Whether it may take longer. Starting Weston's desktop is slow without KVM.
    slow: bool,
    /// Whether there is the disk with `/usr`. Nobody can write to it.
    system: bool,
    /// Whether a file on that is damaged.
    damages_system: bool,
    /// Whether there is a disk. It starts out empty.
    disk: bool,
    /// Whether there is a TPM. It's as empty as the disk.
    tpm: bool,
    /// What can't be anywhere on that afterwards.
    hidden: &'static [&'static str],
    /// Whether that has a home where older versions of Minux had it.
    old_home: bool,
    /// Whether that has the icon for the home that LXQt's desktop used to make.
    old_icon: bool,
    /// Whether the test stops something in the middle of a change to the disk.
    crashes_disk: bool,
    network: Wire,
    /// Whether there is a sound card.
    sound: Sound,
    /// Whether the system trusts the certificates of the fake internet.
    trusts_fake: bool,
    /// Whether it also has the program in `examples/c/`, built with nothing but the sysroot.
    c_example: bool,
    /// Whether it also has the one in `examples/rust/`, built with the toolchain for that.
    rust_example: bool,
    /// Whether the fake internet has the programs from [`hatpak::for_tests`].
    hatpaks: bool,
    /// Which of [our own](hatpak::own_for_tests) are there too, as `https://example.com/NAME.hatpak`.
    /// They need Qt.
    own_hatpaks: &'static [&'static str],
    /// The image's own service list. Only for a CD.
    services: Option<&'static str>,
    /// Whether it also has the C++ test.
    cxx_test: bool,
    /// Adds a program that uses shared libraries, and those.
    library_test: bool,
    /// Adds the programs that test the bus.
    bus_test: bool,
    /// Adds the programs that try what Plasma could do on the bus.
    plasma_bus: bool,
    /// Whether it also has the test of Qt.
    qt_test: bool,
    /// Whether it also has the programs that use GTK.
    gtk: bool,
    /// Whether it also has the program that starts others with GLib.
    glib_test: bool,
    /// Whether it's the distro in `examples/distro/` instead of Minux itself.
    distro: bool,
    /// Whether the disk that it starts from has an older version too.
    versions: bool,
    /// Whether the fake internet has newer versions, and the disk takes them.
    updates: bool,
    /// If there is any, it runs a second time with the same disk, and the output must
    /// contain these.
    second_run: &'static [&'static str],
    /// How often it runs again with the same disk after it stopped while a program wrote
    /// to that.
    cuts: usize,
}

impl Test {
    /// Most tests pass if they get to the end.
    const DEFAULT: Self = Self {
        name: "",
        options: "",
        exit: SUCCESS,
        output: &[],
        second_output: &[],
        steps: &[],
        absolute_mouse: false,
        graphics_card: true,
        gpu: Gpu::None,
        cores: 1,
        fixed_cores: false,
        fast: false,
        as_run: false,
        slow: false,
        system: false,
        damages_system: false,
        disk: false,
        tpm: false,
        hidden: &[],
        old_home: false,
        old_icon: false,
        reboots: false,
        crashes_disk: false,
        network: Wire::None,
        sound: Sound::None,
        trusts_fake: false,
        c_example: false,
        rust_example: false,
        hatpaks: false,
        own_hatpaks: &[],
        services: None,
        cxx_test: false,
        library_test: false,
        bus_test: false,
        plasma_bus: false,
        qt_test: false,
        gtk: false,
        glib_test: false,
        distro: false,
        versions: false,
        updates: false,
        second_run: &[],
        cuts: 0,
    };

    /// These go on until someone turns the computer off.
    const AS_RUN: Self = Self {
        exit: 0,
        absolute_mouse: true,
        cores: CORES,
        as_run: true,
        system: true,
        disk: true,
        network: Wire::Fake,
        ..Self::DEFAULT
    };

    /// Whether it starts from a disk, as for people. The others use a CD.
    fn is_installed(&self) -> bool {
        self.as_run || self.versions
    }

    /// The large programs that only the image of this test has.
    fn own_programs(&self) -> &'static [&'static str] {
        match self.name.split('-').next() {
            Some("c") => C_TESTS,
            Some("fish") => FISH,
            Some("system") => FISH,
            Some("weston") if self.name == "weston-rights" => WESTON_AND_C_TESTS,
            Some("weston") => WESTON,
            Some("lxqt" | "kde") => LXQT,
            Some("home") => HOME_TESTS,
            _ if self.distro => DISTRO,
            _ if self.services.is_some() => FISH,
            Some("labwc") if self.name == "labwc-rights" => LABWC_AND_C_TESTS,
            Some("labwc") => LABWC,
            _ => own_programs(self.options),
        }
    }
}

/// A test in the `tests` program, by its number there.
macro_rules! program_test {
    ($name:literal, $number:literal $(, $output:literal)*) => {
        Test {
            name: $name,
            options: concat!("init=tests exit argument=", $number),
            output: &[$($output,)* "all as expected"],
            ..Test::DEFAULT
        }
    };
}

/// Ends the name of a test that runs without the IPC fast path.
macro_rules! slow {
    () => {
        "-slow"
    };
}

/// Tests messages, unmapping and killing with so many CPUs, whatever `--cores` says.
macro_rules! stress_test {
    ($name:literal, $cores:literal) => {
        Test {
            name: $name,
            options: "init=tests exit argument=30",
            cores: $cores,
            fixed_cores: true,
            output: &[
                concat!("CPUs: ", $cores),
                concat!("threads that ran at the same time: ", $cores),
                "unmapping: ",
                "killing: ",
                "all as expected",
            ],
            ..Test::DEFAULT
        }
    };
}

/// An IPC test. It runs without the fast path, too.
macro_rules! ipc_test {
    ($name:literal, $number:literal) => {
        Test {
            name: $name,
            options: concat!("init=tests exit argument=", $number),
            output: &["all as expected"],
            ..Test::DEFAULT
        }
    };
    ($name:literal, $number:literal, slow) => {
        Test {
            name: concat!($name, slow!()),
            options: concat!("init=tests exit slow-ipc argument=", $number),
            output: &["all as expected", "\n0 fast switches"],
            ..Test::DEFAULT
        }
    };
}

/// A test in the `ctests` program, by its number there.
macro_rules! c_test {
    ($name:literal, $number:literal $(, $output:literal)*) => {
        Test {
            name: $name,
            options: concat!("init=ctests exit argument=", $number),
            output: &[$($output,)* "all as expected"],
            ..Test::DEFAULT
        }
    };
}

/// Where the text starts in the first window, and in the second.
const SHELL: (usize, usize) = (42, 64);
/// How tall its window is, title and borders included.
const SHELL_HEIGHT: usize = 506;
const SNAKE: (usize, usize) = (98, 104);

/// Opens and closes one window after another, more than fit at once. Each comes
/// up a bit further to the right and down.
const MANY_WINDOWS: [Step; 41] = {
    let mut steps = [Log("init: ps2 is ready"); 41];
    steps[1] = Move(1000, 1000);
    steps[2] = Window(SHELL.0, SHELL.1, "~> _");
    steps[3] = Keys("s n a k e");
    let mut i = 1;
    while i < 10 {
        steps[4 * i] = Keys(if i == 1 { "ret" } else { "up ret" });
        // Always in the same place, because it's free again.
        steps[4 * i + 1] = Window(SNAKE.0, SNAKE.1, "Arrows or WASD steer");
        steps[4 * i + 2] = Keys("q");
        steps[4 * i + 3] = Window(SHELL.0, SHELL.1, "~> snake\nme@minux ~> _");
        i += 1;
    }
    steps[40] = Keys("e x i t ret");
    steps
};

/// What a program says that can't draw in 3D.
const NO_3D: &[Step] = &[
    Attach,
    Serial("me\x1b[m@"),
    Type("gpu-test\r"),
    Serial("gpu-test: this computer shares no graphics card for 3D\r\n"),
    // A download that wants the card isn't asked about. It just isn't there.
    Type("cp /usr/bin/cat .; echo gpu > cat.needs; ./cat /dev/dri/renderD128\r"),
    Serial("renderD128: No such file or directory\r\n"),
    Type("exit\r"),
];

const TESTS: &[Test] = &[
    Test {
        name: "boot",
        options: "test=boot",
        exit: SUCCESS,
        output: &["Minux 0.1.0\r\n", "test boot: ok"],
        ..Test::DEFAULT
    },
    Test {
        name: "format",
        options: "test=format",
        exit: SUCCESS,
        output: &["dec=-42 hex=0xdeadbeef str=ok"],
        ..Test::DEFAULT
    },
    Test {
        name: "panic",
        options: "test=panic",
        exit: FAILURE,
        output: &["KERNEL PANIC", "selftest.rs", "deliberate test panic"],
        ..Test::DEFAULT
    },
    Test {
        name: "nested-panic",
        options: "test=nested-panic",
        exit: FAILURE,
        output: &["KERNEL PANIC"],
        ..Test::DEFAULT
    },
    Test {
        name: "breakpoint",
        options: "test=breakpoint",
        exit: SUCCESS,
        output: &["breakpoint at 0xffffffff8", "test breakpoint: ok"],
        ..Test::DEFAULT
    },
    Test {
        name: "timer",
        options: "test=timer",
        exit: SUCCESS,
        output: &["ticks in one second", "test timer: ok"],
        ..Test::DEFAULT
    },
    Test {
        name: "invalid-opcode",
        options: "test=invalid-opcode",
        exit: FAILURE,
        output: &["invalid opcode (vector 6, error 0x0)"],
        ..Test::DEFAULT
    },
    Test {
        name: "page-fault",
        options: "test=page-fault",
        exit: FAILURE,
        output: &[
            "faulting address 0x12345000",
            "page fault (vector 14, error 0x0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "protection-fault",
        options: "test=protection-fault",
        exit: FAILURE,
        output: &["general protection fault (vector 13, error 0x50)"],
        ..Test::DEFAULT
    },
    Test {
        name: "double-fault",
        options: "test=double-fault",
        exit: FAILURE,
        output: &[
            "running on the emergency stack",
            "double fault (vector 8, error 0x0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "frames",
        options: "test=frames",
        exit: SUCCESS,
        output: &["test frames: ok"],
        ..Test::DEFAULT
    },
    Test {
        name: "paging",
        options: "test=paging",
        exit: SUCCESS,
        output: &["test paging: ok"],
        ..Test::DEFAULT
    },
    Test {
        name: "read-unmapped",
        options: "test=read-unmapped",
        exit: FAILURE,
        output: &[
            "faulting address 0xfffffe0000000000",
            "page fault (vector 14, error 0x0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "write-readonly",
        options: "test=write-readonly",
        exit: FAILURE,
        output: &[
            "faulting address 0xfffffe0000000000",
            "page fault (vector 14, error 0x3)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "execute-data",
        options: "test=execute-data",
        exit: FAILURE,
        output: &[
            "faulting address 0xfffffe0000000000",
            "page fault (vector 14, error 0x11)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "write-code",
        options: "test=write-code",
        exit: FAILURE,
        output: &[
            "faulting address 0xffffffff8",
            "page fault (vector 14, error 0x3)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "yield",
        options: "test=yield",
        exit: SUCCESS,
        output: &["test yield: ok"],
        ..Test::DEFAULT
    },
    Test {
        name: "preempt",
        options: "test=preempt",
        exit: SUCCESS,
        output: &["test preempt: ok"],
        ..Test::DEFAULT
    },
    Test {
        name: "thread-reuse",
        options: "test=thread-reuse",
        exit: SUCCESS,
        output: &["test thread-reuse: ok"],
        ..Test::DEFAULT
    },
    Test {
        name: "stack-overflow",
        options: "test=stack-overflow",
        exit: FAILURE,
        output: &[
            "running on the emergency stack",
            "thread 1 overflowed its stack",
            "double fault (vector 8, error 0x0)",
        ],
        ..Test::DEFAULT
    },
    program_test!(
        "programs",
        1,
        "hello from userspace",
        "bad syscalls were refused"
    ),
    program_test!("faults", 2),
    program_test!("user-preempt", 3),
    program_test!("sse", 4),
    program_test!("reuse", 5),
    program_test!("bad-elf", 6),
    program_test!("thread-pointers", 7),
    program_test!("second-thread", 8),
    ipc_test!("ipc-calls", 10),
    ipc_test!("ipc-calls", 10, slow),
    ipc_test!("ipc-death", 11),
    ipc_test!("ipc-death", 11, slow),
    ipc_test!("ipc-rules", 12),
    ipc_test!("ipc-rules", 12, slow),
    program_test!("ipc-notify", 13),
    ipc_test!("ipc-capabilities", 14),
    ipc_test!("ipc-capabilities", 14, slow),
    ipc_test!("ipc-timeouts", 15),
    ipc_test!("ipc-timeouts", 15, slow),
    program_test!("capabilities", 20),
    program_test!("regions", 21),
    program_test!("mappings", 22),
    program_test!("devices", 23),
    program_test!("screen", 24),
    program_test!("files", 25),
    program_test!("registers", 26),
    program_test!("page-faults", 27),
    program_test!("urgencies", 32),
    stress_test!("stress-1", 1),
    stress_test!("stress-2", 2),
    stress_test!("stress-4", 4),
    Test {
        name: "busy-4",
        options: "init=tests exit argument=31",
        cores: 4,
        fixed_cores: true,
        output: &["all as expected"],
        ..Test::DEFAULT
    },
    Test {
        name: "busy-1",
        slow: true,
        options: "init=tests exit argument=31",
        fixed_cores: true,
        output: &["all as expected"],
        ..Test::DEFAULT
    },
    c_test!(
        "c-library",
        1,
        "printf says 42 0.50 ok",
        "fprintf says 42 0.50 ok"
    ),
    c_test!("c-general", 14, "general: 0 failures"),
    // The checksums are what Pixman 0.46.4 gets on Linux.
    c_test!(
        "c-pixman",
        2,
        "operators a3c2c39d",
        "transforms e19a77d0",
        "linear 950ce47d",
        "radial 58be9385",
        "conical fc594450",
        "shapes efa8c586"
    ),
    c_test!("c-files", 3, "Minux on x86_64"),
    // The same goes for libxkbcommon 1.13.1.
    c_test!("c-keyboard", 4, "keymap 39846 7c56f087"),
    c_test!("c-waiting", 6),
    c_test!("c-wayland", 7),
    c_test!("c-text", 8),
    // GLib, libxml2 and FriBidi.
    c_test!("c-desktop", 15),
    c_test!("c-threads", 11),
    // And for Cairo 1.18.4.
    c_test!(
        "c-cairo",
        10,
        "shapes 327a2eea",
        "lines cd213ffd",
        "clip 9781a615",
        "words 08aa11d1"
    ),
    // And for fontconfig 2.17.1 and FreeType 2.15.0 with Cairo.
    Test {
        name: "c-fonts",
        options: "exit argument=39",
        output: &[
            "shaping 2e10dc69",
            "fonts f594fc70",
            "all as expected",
            "init: ctests finished: Exited(0)",
        ],
        system: true,
        ..Test::DEFAULT
    },
    Test {
        name: "c-file-service",
        options: "exit argument=15",
        output: &["all as expected", "init: ctests finished: Exited(0)"],
        system: true,
        ..Test::DEFAULT
    },
    Test {
        name: "c-programs",
        options: "exit argument=35",
        output: &["all as expected", "init: ctests finished: Exited(0)"],
        system: true,
        ..Test::DEFAULT
    },
    Test {
        name: "c-programs-threads",
        options: "exit argument=36",
        output: &["all as expected", "init: ctests finished: Exited(0)"],
        system: true,
        ..Test::DEFAULT
    },
    Test {
        name: "c-memory",
        options: "exit argument=42",
        output: &["all as expected", "init: ctests finished: Exited(0)"],
        ..Test::DEFAULT
    },
    Test {
        name: "c-lazy",
        options: "exit argument=60",
        output: &["all as expected", "init: ctests finished: Exited(0)"],
        ..Test::DEFAULT
    },
    Test {
        name: "c-lazy-smp",
        options: "exit argument=60",
        output: &["all as expected", "init: ctests finished: Exited(0)"],
        cores: 4,
        fixed_cores: true,
        ..Test::DEFAULT
    },
    Test {
        name: "c-guard",
        options: "exit argument=61",
        output: &[
            "the guard page is next",
            "segmentation fault: can't write",
            "init: ctests finished: Exited(139)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "c-trap",
        options: "exit argument=65",
        output: &[
            "the trap is next",
            "stopped by CPU exception 6, at 0x",
            "init: ctests finished: Exited(",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "c-own-guard",
        options: "exit argument=62",
        output: &[
            "the protected variable is next",
            "init: ctests finished: Exited(139)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "c-code-guard",
        options: "exit argument=63",
        output: &[
            "the protected code is next",
            "init: ctests finished: Exited(139)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "memory-pool",
        options: "exit argument=41",
        output: &[
            "demo: limits hold, and all of it came back",
            "demo: one program took everything, and there was still some for services",
            "init: demo finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "fish-memory-restart",
        options: "exit argument=51",
        system: true,
        output: &[
            "init: restarting fish: it used memory",
            "init: fish finished: ",
            "init: all done",
        ],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            // Nobody can ask for that, because everything ends with it.
            Type("service restart memory\r"),
            Serial("all of them would end"),
            // But it could crash. Here it does when a program wants more than there is.
            Type("yes | sort\r"),
            Log("init: restarting fish"),
            // The new fish has memory again, and so do its programs.
            Serial("me\x1b[m@"),
            Type("seq 3 | sort -r\r"),
            Serial("3\r\n2\r\n1\r\n"),
            Type("exit\r"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "fish-driver-restart",
        options: "exit argument=38",
        network: Wire::Fake,
        system: true,
        output: &[
            "init: restarting netcard: someone asked for it",
            "net: the card is back",
            "init: fish finished: ",
            "init: all done",
        ],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("set kept still here; ping -c 1 example.com\r"),
            Serial("1 sent, 1 answered\r\n"),
            Type("service restart netcard\r"),
            Log("net: the card is back"),
            // It's the same fish.
            Type("echo $kept; ping -c 1 example.com\r"),
            Serial("still here\r\n"),
            Serial("1 sent, 1 answered\r\n"),
            Type("exit\r"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // A stopped service only starts when someone says so.
        name: "fish-service-stop",
        options: ONE_SERIAL,
        network: Wire::Fake,
        system: true,
        output: &[
            "init: netcard finished: someone stopped it",
            "init: started netcard",
            "net: the card is back",
            "init: fish finished: ",
            "init: all done",
        ],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("set kept still here; service stop files\r"),
            Serial("service: files could get lost without it"),
            Type("service stop memory\r"),
            Serial("all of them would end"),
            // Fish has something of that one.
            Type("service stop net\r"),
            Serial("service: no working shell would be left to start it again\r\n"),
            Type("service start netcard\r"),
            Serial("service: it already runs\r\n"),
            Type("service stop netcard\r"),
            Serial("stopping netcard\r\n"),
            Log("init: netcard finished: someone stopped it"),
            // Long enough for init to look after all of them a few times.
            Type("sleep 4; service | command grep netcard\r"),
            Serial("netcard          stopped\r\n"),
            Type("service stop netcard; service restart netcard\r"),
            Serial("service: it isn't running\r\n"),
            Serial("service: it isn't running\r\n"),
            Type("service start netcard\r"),
            Serial("starting netcard\r\n"),
            Log("net: the card is back"),
            Type("echo $kept; ping -c 1 example.com\r"),
            Serial("still here\r\n"),
            Serial("1 sent, 1 answered\r\n"),
            Type("exit\r"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "c-network",
        options: "exit argument=34",
        network: Wire::Fake,
        trusts_fake: true,
        system: true,
        output: &["all as expected", "init: ctests finished: Exited(0)"],
        ..Test::DEFAULT
    },
    Test {
        name: "services",
        options: "exit argument=1",
        output: &[
            "init: started names",
            "init: names is ready",
            "init: started demo",
            "demo: 2 + 3 = 5, says the adder",
            "demo: looking up serial: Err(NotFound)",
            "init: demo finished: Exited(0)",
            "init: all done",
        ],
        second_output: &[
            "hello from the serial driver\r\n",
            "this line came through shared memory, because it is too long for registers\r\n",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "crashing-services",
        options: "exit argument=2",
        output: &[
            "init: restarting adder: Killed { vector: 6",
            "demo: and it's back: 40 + 0 = 40",
            "demo: and it's back: 40 + 1 = 41",
            "init: crasher finished: Exited(0)",
            "init: all done",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "hopeless-service",
        options: "exit argument=2",
        output: &[
            "init: restarting hopeless: Exited(1)",
            "init: restarting hopeless: Exited(1)",
            "init: restarting hopeless: Exited(1)",
            "init: giving up on hopeless: Exited(1)",
            "init: all done",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "blood",
        options: "exit argument=4",
        // The demo also logs the crash, before or after init does.
        output: &[
            "init: greeter is ready",
            "demo: greeted twice, refused twice",
            "demo: Blood adds up",
            "init: restarting greeter: Exited(2)",
            "demo: and it's back",
            "init: demo finished: Exited(0)",
            "init: all done",
        ],
        second_output: &[
            "hello demo, from Blood on Minux! Visit 1\r\n",
            "hello demo, from Blood on Minux! Visit 2\r\n",
            "index 7 out of bounds for len 3",
            "hello demo again, from Blood on Minux! Visit 1\r\n",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "blood-ungranted",
        options: "exit argument=4",
        output: &[
            "demo: looking up greeter: Err(NotFound)",
            "init: stranger finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "hanging-service",
        options: "exit argument=6",
        output: &[
            "demo: gave up on the adder",
            "init: restarting adder: it stopped answering",
            "demo: it's back: 40 + 2 = 42",
            "init: demo finished: Exited(0)",
            "init: all done",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "typing",
        options: "exit argument=7",
        output: &[
            "init: ps2 is ready",
            "demo: ready to type",
            "demo: drawn",
            "init: demo finished: Exited(0)",
            "init: all done",
        ],
        steps: &[
            Log("demo: ready to type"),
            Screen("Type something. Escape ends it.\n"),
            Keys("shift-h i comma spc shift-m i n u x x backspace shift-1 ret"),
            Screen("ends it.\nHi, Minux!\n"),
            // Caps lock turns shift around, and only for letters.
            Keys("caps_lock a shift-b 1 shift-2 caps_lock c ret"),
            Screen("Hi, Minux!\nAb1@c\n"),
            Keys("up down left right shift_r-slash ctrl-c"),
            Screen("<up><down><left><right>?<?>"),
            Keys("esc"),
            Log("demo: drawn"),
            Screen("line 48\nline 49"),
            Pixel(640, 0, 0x20_c0_40),
            Pixel(739, 49, 0x20_c0_40),
            Pixel(740, 49, 0),
            Pixel(1279, 0, 0xff_00_00),
            Keys("a"),
        ],
        ..Test::DEFAULT
    },
    // What people get with `cargo xtask run`, with the same options.
    Test {
        name: "distro-rollback-run",
        options: WESTON_OPTIONS,
        steps: &[
            Log("Example Distro 1 from"),
            Keys("down ret"),
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("c a t spc slash e t c slash h o s t n a m e ret"),
            Terminal(489, 159, "\nexample\n"),
            // Its own background and panel.
            Pixel(100, 700, 0x2f_6f_8f),
            Pixel(600, 16, 0x20_30_40),
            Quit,
        ],
        distro: true,
        ..Test::AS_RUN
    },
    Test {
        name: "distro-run",
        options: WESTON_OPTIONS,
        output: &[
            "init: using the service list of this image",
            "init: extra is ready",
        ],
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("c a t spc slash e t c slash h o s t n a m e ret"),
            Terminal(489, 159, "\nnewer\n"),
            // Its settings make no sense, so these are the first ones.
            Log("/etc/xdg/weston/weston.ini is missing or makes no sense"),
            Pixel(600, 700, 0x8a_84_81),
            Quit,
        ],
        distro: true,
        ..Test::AS_RUN
    },
    Test {
        name: "run",
        options: WESTON_OPTIONS,
        steps: &[
            // There is no window until someone opens one.
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            // The browser, which needs no terminal.
            Point(54, 16),
            Button(true),
            Button(false),
            Log("launcher: started netsurf"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // Without Weston there are no windows, so everything on the desktop starts again.
        name: "service-run",
        slow: true,
        options: WESTON_OPTIONS,
        output: &[
            "init: panel is ready",
            "init: restarting compositor: someone asked for it",
            "init: panel is ready",
        ],
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("s e r v i c e spc r e s t a r t spc f i l e s ret"),
            Terminal(
                489,
                159,
                "service: files could get lost without it, so it has to keep running",
            ),
            Keys("s e r v i c e spc r e s t a r t spc n o p e ret"),
            Terminal(489, 159, "service: there is no such service"),
            Keys("s e r v i c e spc r e s t a r t spc c o m p o s i t o r ret"),
            // Not the old window, which has more in it.
            Terminal(489, 159, "> _"),
            Pixel(20, 20, 0x55_55_55),
            // All of them don't fit in the window.
            Keys("s e r v i c e spc shift-backslash spc h e a d ret"),
            Terminal(489, 159, "\ncompositor       running\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // The panel needs the launcher, and the terminal needs neither.
        name: "service-stop-run",
        slow: true,
        options: WESTON_OPTIONS,
        output: &[
            "init: panel finished: it needs launcher",
            "init: launcher finished: someone stopped it",
            "init: launcher is ready",
            "init: panel is ready",
        ],
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("s e r v i c e spc s t o p spc l a u n c h e r ret"),
            Terminal(
                489,
                159,
                "stopping launcher\nthese need it, so they stop too: panel\n",
            ),
            Log("init: launcher finished"),
            Keys("s e r v i c e spc s t o p spc g p u ret"),
            Terminal(
                489,
                159,
                "service: no working shell would be left to start it again",
            ),
            Keys("s e r v i c e spc s t a r t spc l a u n c h e r ret"),
            Log("init: launcher is ready"),
            Log("init: panel is ready"),
            // The pointer is still on the button.
            Point(600, 750),
            Pixel(20, 20, 0x55_55_55),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // Someone may restart the panel as often as they like, also right after the start.
        // Weston itself would end, or stop waiting for the panel.
        name: "panel-run",
        slow: true,
        options: WESTON_OPTIONS,
        output: &["init: restarting panel: someone asked for it"; 8],
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("f o r spc i spc i n spc 1 spc 2 spc 3 spc 4 spc 5 spc 6 spc 7 spc 8 semicolon"),
            Keys("s e r v i c e spc r e s t a r t spc p a n e l semicolon"),
            Keys("s l e e p spc 3 semicolon e n d semicolon e c h o spc o v e r ret"),
            Terminal(489, 159, "\nover\n"),
            // Where nothing draws, the screen is black. So these are from the last one.
            Point(600, 750),
            Pixel(20, 20, 0x55_55_55),
            Pixel(600, 700, 0x8a_84_81),
            // And it works.
            Point(20, 16),
            Button(true),
            Button(false),
            Log("init: started terminal-2"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "poweroff-run",
        slow: true,
        options: WESTON_OPTIONS,
        output: &[
            "init: turning off",
            "init: all files are on the disk",
            "init: disk finished: the computer turns off",
        ],
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("m k d i r spc k e p t ret p o w e r o f f ret"),
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "reboot-run",
        slow: true,
        options: WESTON_OPTIONS,
        output: &["init: all files are on the disk"],
        reboots: true,
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("m k d i r spc k e p t ret r e b o o t ret"),
            Log("init: restarting the computer\r\nMinux "),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            // Without the colors of `ls`.
            Keys("e c h o spc k shift-8 ret"),
            Terminal(489, 159, "\nkept\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // Changes the system from inside, and finds its way back.
    Test {
        name: "system-run",
        slow: true,
        options: HEADLESS_OPTIONS,
        output: &[
            "Minux one 10",
            "updates: the next start has a new version",
            "init: restarting the computer",
            "Minux two 20",
            "init: restarting the computer",
            "Minux one 10",
        ],
        reboots: true,
        updates: true,
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("system; system status; system update; echo a $status\r"),
            Serial("Usage: system "),
            Serial("Minux zero: runs now\r\n"),
            Serial("Name an image once: system switch"),
            Serial("a 1\r\n"),
            // None of these get in, whatever is wrong.
            Type("system switch -y example.com/test/unsigned:0; echo b $status\r"),
            Serial("nobody signed this image"),
            Serial("b 1\r\n"),
            Type("system switch -y example.com/cut/system; echo c $status\r"),
            Serial("example.com/v2/cut/system/blobs/"),
            Serial("c 1\r\n"),
            Type("system switch -y example.com/changed/old:0; echo d $status\r"),
            Serial("it's damaged, or someone changed it\r\n"),
            Serial("d 1\r\n"),
            Type("system switch example.com/test/old:0; system status | cat; echo e $status\r"),
            Serial("This image is signed with the key "),
            Serial("Trust it? [y/N] "),
            Type("\r"),
            Serial("Installed nothing\r\nMinux zero: runs now\r\ne 0\r\n"),
            Type("system switch example.com/test/system\r"),
            SerialAfter(
                "Looking at example.com/test/system:latest",
                "Trust it? [y/N] ",
            ),
            Type("y\r"),
            Serial("Minux one is installed. To start it: reboot\r\n"),
            Type("system status | cat; echo f; reboot\r"),
            Serial(concat!(
                "Minux one 10: starts next\r\n    example.com/test/system:latest\r\n",
                "Minux zero: runs now, but not after a restart\r\n",
                "Updates have to be signed with the key ",
            )),
            SerialAfter("f\r\n", "Welcome to fish"),
            SerialAfter("Welcome to fish", "me\x1b[m@"),
            // The new one. Now the disk knows whom to trust.
            Type("cat /usr/lib/os-release; system status | cat; system update\r"),
            Serial("PRETTY_NAME=\"Minux one\"\r\n"),
            Serial("Minux one 10: runs now\r\n"),
            Serial("There is nothing new\r\n"),
            Type("system switch -y example.com/test/foreign:0; echo g $status\r"),
            Serial("g 1\r\n"),
            Type("system switch -y example.com/test/old:0; echo h $status\r"),
            Serial("h 1\r\n"),
            Type("curl -s https://example.com/publish; system update; echo i $status\r"),
            Serial("Minux two is installed. To start it: reboot\r\n"),
            Serial("i 0\r\n"),
            Type("system rollback; system status | cat; echo j\r"),
            Serial("Minux one 10 starts next. For that: reboot\r\nMinux one 10: runs now\r\n"),
            Serial("j\r\n"),
            Type("system update; echo k; reboot\r"),
            Serial("Minux two 20 was installed already, and starts next. For that: reboot\r\n"),
            SerialAfter("k\r\n", "Welcome to fish"),
            SerialAfter("Welcome to fish", "me\x1b[m@"),
            Type("cat /usr/lib/os-release; system rollback; echo went back; reboot\r"),
            Serial("PRETTY_NAME=\"Minux two\"\r\nMinux one 10 starts next."),
            SerialAfter("went back\r\n", "Welcome to fish"),
            SerialAfter("Welcome to fish", "me\x1b[m@"),
            Type("echo m; cat /usr/lib/os-release; system status | cat\r"),
            Serial("m\r\nPRETTY_NAME=\"Minux one\"\r\nMinux one 10: runs now\r\n"),
            SerialAfter("m\r\n", "Minux two 20: installed\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // One user without a password needs no login. The second one makes the login screen
        // show, after logging out and after a restart, and sees nothing of the first.
        name: "accounts-run",
        slow: true,
        options: WESTON_OPTIONS,
        output: &[
            "init: me is logged in",
            "init: me logs out",
            "accounts: wrong password for bob",
            "init: bob is logged in",
            "init: restarting the computer",
            "init: login is ready",
            "init: bob is logged in",
            "init: bob logs out",
        ],
        reboots: true,
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("t o u c h spc m i n e ret u s e r spc a d d spc b o b ret"),
            // Whoever adds users needs a password.
            Terminal(489, 159, "New password: _"),
            Keys("m e 1 ret"),
            Terminal(489, 159, "The same again: _"),
            Keys("m e 1 ret"),
            Terminal(489, 159, "New password (empty for none): _"),
            Keys("h i 1 ret"),
            Terminal(489, 159, "The same again: _"),
            Keys("h i 1 ret"),
            Terminal(489, 159, "so keep it secret.\n  @minux  > _"),
            Keys("u s e r ret"),
            Terminal(
                489,
                159,
                "\n  bob              has a password, encrypted home\n",
            ),
            // The login screen starts on a small screen, which then shrinks and grows.
            Resize(640, 480),
            Size(640, 480),
            Keys("l o g o u t ret"),
            // The blue button, once it stopped moving.
            Pixel(200, 300, 0x40_78_e8),
            Resize(512, 384),
            Size(512, 384),
            Pixel(136, 252, 0x40_78_e8),
            Resize(1280, 800),
            Size(1280, 800),
            // The other user is the second one.
            Pixel(520, 460, 0x40_78_e8),
            Keys("right"),
            Pixel(655, 303, 0xcc_6b_3d),
            Keys("n o ret"),
            Log("accounts: wrong password for bob"),
            Keys("h i 1 ret"),
            Log("init: bob is logged in"),
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            // Without the colors of the shell's own `ls`, which the test can't read.
            Keys("p w d semicolon spc c o m m a n d spc l s spc dot dot ret"),
            Terminal(489, 159, "\n/var/home/bob\nbob\n"),
            Keys("c l e a r semicolon c o m m a n d spc l s spc minus 1 ret"),
            Terminal(489, 159, "Desktop\nDocuments\nDownloads\nMusic\nPictures\n"),
            Keys("u s e r spc a d d spc e v e ret"),
            Terminal(489, 159, "New password (empty for none): _"),
            Keys("ret"),
            Terminal(489, 159, "The same again: _"),
            Keys("ret"),
            Terminal(
                489,
                159,
                "user: only someone who manages users may do that\n",
            ),
            Keys("r e b o o t ret"),
            Log("init: restarting the computer\r\nMinux "),
            // The log has all else already from before.
            Pixel(520, 460, 0x40_78_e8),
            Keys("right"),
            Pixel(655, 303, 0xcc_6b_3d),
            Keys("h i 1 ret"),
            // The button in the panel asks first.
            Pixel(20, 20, 0x55_55_55),
            Point(86, 16),
            Button(true),
            Button(false),
            Log("launcher: started leave"),
            Pause(3000),
            Keys("ret"),
            Log("init: bob logs out"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // The reset button is no way around the wait after too many wrong passwords.
        name: "accounts-wait-run",
        slow: true,
        options: WESTON_OPTIONS,
        output: &[
            "init: me logs out",
            "accounts: wrong password for bob",
            "Minux ",
            "accounts: bob has to wait",
            "init: bob is logged in",
        ],
        reboots: true,
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("u s e r spc a d d spc b o b ret"),
            // Whoever adds users needs a password.
            Terminal(489, 159, "New password: _"),
            Keys("m e 1 ret"),
            Terminal(489, 159, "The same again: _"),
            Keys("m e 1 ret"),
            Terminal(489, 159, "New password (empty for none): _"),
            Keys("h i 1 ret"),
            Terminal(489, 159, "The same again: _"),
            Keys("h i 1 ret"),
            Terminal(489, 159, "so keep it secret.\n  @minux  > _"),
            Keys("l o g o u t ret"),
            Pixel(520, 460, 0x40_78_e8),
            Keys("right"),
            Pixel(655, 303, 0xcc_6b_3d),
            Keys("n o ret"),
            Log("accounts: wrong password for bob\r\n"),
            Keys("n o ret"),
            Log("accounts: wrong password for bob\r\naccounts: wrong password for bob\r\n"),
            Keys("n o ret"),
            Log(
                "accounts: wrong password for bob\r\naccounts: wrong password for bob\r\naccounts: wrong password for bob\r\n",
            ),
            Keys("n o ret"),
            Log(
                "accounts: wrong password for bob\r\naccounts: wrong password for bob\r\naccounts: wrong password for bob\r\naccounts: wrong password for bob\r\n",
            ),
            Keys("n o ret"),
            Log(
                "accounts: wrong password for bob\r\naccounts: wrong password for bob\r\naccounts: wrong password for bob\r\naccounts: wrong password for bob\r\naccounts: wrong password for bob\r\n",
            ),
            Reset,
            Log("accounts: wrong password for bob\r\nMinux "),
            // Once, QEMU took no picture here, probably because the graphics card started again.
            Pause(8000),
            Pixel(520, 460, 0x40_78_e8),
            Keys("right"),
            Pixel(655, 303, 0xcc_6b_3d),
            // Even the right one has to wait.
            Keys("h i 1 ret"),
            Log("accounts: bob has to wait"),
            Pause(30_000),
            Keys("h i 1 ret"),
            Log("init: bob is logged in"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // Adding and removing users takes a password, and with that the home gets encrypted.
        name: "accounts-confirm-run",
        slow: true,
        options: WESTON_OPTIONS,
        output: &[
            "init: me is logged in",
            "accounts: wrong password for me",
            "init: me logs out",
            "accounts: the home of me is encrypted",
            "accounts: removed the old files of me",
            "init: me is logged in",
            "home: opened the one of me",
        ],
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("t o u c h spc m i n e ret u s e r spc a d d spc b o b ret"),
            Terminal(489, 159, "New password: _"),
            Keys("m e 1 ret"),
            Terminal(489, 159, "The same again: _"),
            Keys("m e 1 ret"),
            Terminal(489, 159, "New password (empty for none): _"),
            Keys("ret"),
            Terminal(489, 159, "The same again: _"),
            Keys("ret"),
            Terminal(489, 159, "The same again:\n  @minux  > _"),
            Keys("c l e a r semicolon spc u s e r spc r e m o v e spc b o b ret"),
            Terminal(489, 159, "Your password: _"),
            Keys("n o ret"),
            Log("accounts: wrong password for me"),
            Keys(
                "c l e a r semicolon spc u s e r spc r e m o v e spc b o b semicolon spc u s e r ret",
            ),
            Terminal(489, 159, "Your password: _"),
            Keys("m e 1 ret"),
            Terminal(
                489,
                159,
                "* me               has a password, encrypted at the next login, manages users\n  @minux",
            ),
            Keys("l o g o u t ret"),
            Log("init: login is ready"),
            Pause(3000),
            Keys("m e 1 ret"),
            Log("home: opened the one of me"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys(
                "c l e a r semicolon spc c o m m a n d spc l s spc m i n e semicolon spc u s e r ret",
            ),
            Terminal(
                489,
                159,
                "mine\n* me               has a password, encrypted home, manages users\n",
            ),
            Keys("c l e a r semicolon spc u s e r spc r e c o v e r y ret"),
            Terminal(489, 159, "Your password: _"),
            Keys("m e 1 ret"),
            Terminal(489, 159, "so keep it secret.\n  @minux  > _"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "power-button-run",
        slow: true,
        options: CONSOLE_OPTIONS,
        output: &[
            "init: someone pressed the power button",
            "init: all files are on the disk",
        ],
        steps: &[Screen("> _"), PowerButton],
        ..Test::AS_RUN
    },
    Test {
        // A right click opens a menu for a terminal.
        name: "labwc-run",
        options: LABWC_OPTIONS,
        steps: &[
            Log("init: ps2 is ready"),
            Point(60, 60),
            RightButton(true),
            RightButton(false),
            Pixel(125, 80, 0xfcfbfa),
            Point(90, 72),
            Button(true),
            Button(false),
            Terminal(280, 173, "> _"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "labwc-permission-run",
        options: LABWC_OPTIONS,
        slow: true,
        steps: &[
            Log("init: ps2 is ready"),
            Point(60, 60),
            RightButton(true),
            RightButton(false),
            Pixel(125, 80, 0xfcfbfa),
            Point(90, 72),
            Button(true),
            Button(false),
            Terminal(280, 173, "> _"),
            Keys(
                "c a t spc slash u s r slash b i n slash c a t spc shift-dot spc c a t semicolon spc e c h o spc apostrophe d i r e c t o r y spc shift-grave_accent slash shift-d apostrophe spc shift-dot spc c a t dot n e e d s semicolon spc c l e a r semicolon spc e c h o spc 1 ret",
            ),
            // Keys can get lost while a busy computer copies that.
            Terminal(280, 173, "1\n"),
            Keys(
                "m k d i r spc shift-d semicolon spc e c h o spc y e s spc shift-dot spc shift-d slash l semicolon spc c l e a r semicolon spc e c h o spc 2 ret",
            ),
            Terminal(280, 173, "2\n"),
            Keys(
                "n e t s u r f spc shift-7 spc dot slash c a t spc shift-d slash l spc shift-dot spc l semicolon spc p e r m i s s i o n s spc shift-dot shift-dot spc l ret",
            ),
            Pixel(678, 458, 0x1a_1a_1a),
            Pause(8000),
            Pixel(678, 458, 0x1a_1a_1a),
            Keys("tab ret"),
            Pause(500),
            Keys("c l e a r semicolon spc c a t spc l ret"),
            Terminal(280, 173, "\ncat     yes     ~/cat   ~/D"),
            Keys("c l e a r semicolon spc p e r m i s s i o n s spc f o r g e t spc c a t ret"),
            Terminal(280, 173, "cat asks again when it starts next"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "doom-sound-run",
        slow: true,
        options: WESTON_OPTIONS,
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash d o o m dot h a t p a k ret",
            ),
            Terminal(489, 159, "Installed doom 1.0. Type doom to start it"),
            // The title picture, and the pistol in a new game.
            Keys("d o o m ret"),
            Pixel(778, 498, 0x28_54_1c),
            Keys("esc ret ret ret"),
            Pixel(1060, 678, 0x38_38_38),
            Pixel(504, 644, 0x5c_01_01),
            Pixel(778, 530, 0x80_01_01),
            // One shot, so there are 49 bullets left. Then Doom's window closes.
            Keys("ctrl"),
            Pixel(504, 644, 0x30_30_30),
            // It goes into the first place, under the name a.
            Keys("f2"),
            Keys("ret"),
            Keys("a"),
            Keys("ret"),
            Pause(1000),
            Keys("f10"),
            Keys("y"),
            Terminal(489, 159, "minux  > _"),
            // The saved game goes on with 49.
            Keys("c l e a r semicolon spc d o o m spc minus l o a d g a m e spc 0 ret"),
            // Weston puts this window somewhere else.
            Pixel(862, 575, 0x38_38_38),
            Pixel(306, 541, 0x30_30_30),
            Keys("f10"),
            Keys("y"),
            Terminal(489, 159, "minux  > _"),
            Quit,
        ],
        sound: Sound::Doom("DSPISTOL"),
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["doom"],
        ..Test::AS_RUN
    },
    Test {
        name: "easton-run",
        options: EASTON_OPTIONS,
        steps: &[
            Window(SHELL.0, SHELL.1, "~> _"),
            Keys("p w d ret"),
            Window(SHELL.0, SHELL.1, "~> pwd\n/var/home/me\nme@"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "console-run",
        options: CONSOLE_OPTIONS,
        steps: &[Screen("~> _"), Quit],
        ..Test::AS_RUN
    },
    Test {
        name: "headless-run",
        options: HEADLESS_OPTIONS,
        steps: &[Attach, Serial("~\x1b[m\x1b[m> "), Quit],
        ..Test::AS_RUN
    },
    Test {
        name: "shell-files",
        options: HEADLESS_OPTIONS,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("pwd\r"),
            Serial("\x1b[m\r/var/home/me\r\n"),
            Type("cp /etc/hostname 'my notes'\r"),
            Serial("\x1b]133;D;0"),
            Type("cat ~/my\\ notes\r"),
            Serial("minux\r\n"),
            Type("cd ..\r"),
            Type("ls -p\r"),
            Serial("me\x1b[0m/\r\n"),
            Type("cd /usr/lib\r"),
            Type("grep NAME= os-release\r"),
            Serial("NAME="),
            Type("cp os-release copy\r"),
            Serial("cp: "),
            Type("cd /nowhere\r"),
            Serial("cd: The directory '/nowhere' does not exist"),
            Serial("\x1b]133;D;1"),
            Type("cd os-release\r"),
            Serial("cd: 'os-release' is not a directory"),
            Serial("\x1b]133;D;1"),
            Type("cd /\r"),
            Type("ls\r"),
            Serial("etc"),
            // Each command is a file, and says what it needs in another one.
            Type("cat /usr/share/needs/ls.needs\r"),
            Serial("\r\nmemory\r\n"),
            // Those two are the same program.
            Type("cmp /usr/bin/ls /usr/bin/wget; echo it was $status\r"),
            Serial("it was 0\r\n"),
            Type("false\r"),
            Serial("\x1b]133;D;1"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // Commands get the files in their arguments, and no others.
        name: "only-files",
        options: HEADLESS_OPTIONS,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            // Without the directories that every home starts with.
            Type("rm -r *; echo one > a; echo two > b; echo at (cat a b)\r"),
            Serial("at one two\r\n"),
            // Sed can open files that only its script names. Not here: not another one in
            // the same directory, not one that everybody may read, and none to write.
            Type("echo got (sed 'r b' a) (sed 'r /etc/hostname' a).\r"),
            Serial("got one one.\r\n"),
            Type("sed 'w c' a\r"),
            Serial("sed: "),
            Type("echo left (ls)\r"),
            Serial("left a b\r\n"),
            // This one names files in another file. The current directory is fine then.
            Type("md5sum a /etc/hostname > sums; md5sum -c sums\r"),
            Serial("a: OK\r\n"),
            Serial("/etc/hostname"),
            Serial("\x1b]133;D;1"),
            // Those that change something still can.
            Type("cp a c; cp b c; mkdir -p d/e; mv c d/e; echo is (cat d/e/c)\r"),
            Serial("is two\r\n"),
            Type(
                "cp -r d f; rm -r d sums; sed -i s/two/2/ f/e/c; echo is (cat f/e/*) (command ls)\r",
            ),
            Serial("is 2 a b f\r\n"),
            Type("touch g; tee h < a > g; sort -o a b h; echo is (cat g a)\r"),
            Serial("is one one two\r\n"),
            Type("cd /; echo top (command ls) (command ls var) (find /var/home -name h)\r"),
            Serial("top etc usr var home tmp /var/home/me/h\r\n"),
            Type("cd; pwd; rm -r *; echo none (ls) (command pwd)\r"),
            Serial("none /var/home/me\r\n"),
            Type("cat nothing\r"),
            Serial("cat: nothing: No such file or directory\r\n"),
            Type("rm -f /etc/hostname\r"),
            Serial("rm: "),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // What isn't allowed says so, wherever the shell can see the thing.
        name: "refused-changes",
        options: HEADLESS_OPTIONS,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("mkdir /new; echo made $status\r"),
            Serial("mkdir: '/new': Permission denied\r\n"),
            Serial("made 1\r\n"),
            Type("mkdir -p /var/new/er; echo made $status\r"),
            Serial("mkdir: '/var': Permission denied\r\n"),
            Serial("made 1\r\n"),
            // Those are there, which is all that `-p` asks for.
            Type("mkdir -p /etc /var /usr/bin; echo there $status; mkdir /etc\r"),
            Serial("there 0\r\n"),
            Serial("mkdir: '/etc': File exists\r\n"),
            Type("mkdir /etc/new; mkdir /usr/new\r"),
            Serial("mkdir: '/etc/new': Permission denied\r\n"),
            Serial("mkdir: '/usr/new': Permission denied\r\n"),
            Type("rm -rf /etc 2>| tail -n 1; rm -rf /etc 2> /dev/null; echo removed $status\r"),
            Serial(": Permission denied\r\n"),
            Serial("removed 1\r\n"),
            Type("rmdir /etc /var\r"),
            Serial("rmdir: /etc: Permission denied\r\n"),
            Serial("rmdir: /var: Permission denied\r\n"),
            // Its home is in there, and stays.
            Type("echo mine > a; rm -rf /var 2> /dev/null; echo still $status (cat a)\r"),
            Serial("still 1 mine\r\n"),
            Type("mv /etc b; echo moved $status; mv a /a; echo moved $status (cat a)\r"),
            Serial("Permission denied\r\n"),
            Serial("moved 1\r\n"),
            Serial("Permission denied\r\n"),
            Serial("moved 1 mine\r\n"),
            Type("rm -f /dev/null; echo removed $status\r"),
            Serial("rm: /dev/null: Permission denied\r\n"),
            Serial("removed 1\r\n"),
            // What isn't there is no error with `-f`, and what is allowed still works.
            Type(
                "rm -rf /nothing a; echo fine $status; mkdir -p a/d; rm -r a; test -e a; echo left $status\r",
            ),
            Serial("fine 0\r\n"),
            Serial("left 1\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // A window from Qt, with its mouse and keyboard.
        name: "qt",
        slow: true,
        options: WESTON_OPTIONS,
        qt_test: true,
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(20, 16),
            Button(true),
            Button(false),
            Point(1200, 780),
            Terminal(489, 159, "> _"),
            Keys("q t minus t e s t ret"),
            Pixel(841, 250, 0xe0_c0_40),
            Point(841, 100),
            Button(true),
            Button(false),
            Pixel(841, 250, 0x40_80_e0),
            Keys("shift-h i spc shift-m i n u x ret"),
            Pixel(841, 250, 0x40_c0_60),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // GNOME Text Editor makes a file, and the terminal can read it.
        name: "gtk",
        options: LABWC_OPTIONS,
        gtk: true,
        slow: true,
        steps: &[
            Log("init: ps2 is ready"),
            Point(60, 60),
            RightButton(true),
            RightButton(false),
            Pixel(125, 80, 0xfcfbfa),
            Point(90, 72),
            Button(true),
            Button(false),
            Terminal(280, 173, "> _"),
            Keys("g n o m e minus t e x t minus e d i t o r spc h i dot t x t ret"),
            // Its white page covers the terminal.
            Pixel(640, 500, 0xff_ff_ff),
            Keys("h e l l o"),
            // It asks what to do with the changes, and this is the button to save them.
            Keys("ctrl-q"),
            Pixel(752, 480, 0x35_84_e4),
            Point(752, 494),
            Button(true),
            Button(false),
            Pixel(640, 500, 0x00_00_00),
            Keys("c a t spc h i dot t x t ret"),
            Terminal(280, 173, "\nhello\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // The button for the settings in the menu.
        name: "lxqt-settings",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(396, 731),
            Button(true),
            Button(false),
            Log("launcher: started lxqt-config"),
            Pixel(354, 236, 0x3d_ae_e9),
            // Another one finds the first over the bus, and leaves it to that.
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(396, 731),
            Button(true),
            Button(false),
            Log("launcher: lxqt-config ended"),
            // The one page that is about looks.
            Point(368, 246),
            Button(true),
            Button(false),
            // A busy computer can be too slow for a double click.
            Keys("ret"),
            Log("launcher: started lxqt-config-appearance"),
            Pixel(580, 402, 0xff_ff_dc),
            // Its list of themes, where the light one is chosen.
            Point(397, 325),
            Button(true),
            Button(false),
            Pixel(700, 481, 0x3c_8c_e6),
            Point(573, 228),
            Button(true),
            Button(false),
            Pixel(700, 229, 0x46_93_e7),
            Point(888, 597),
            Button(true),
            Button(false),
            // The panel is another program, and follows at once.
            Pixel(900, 790, 0x41_3e_3d),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // GNOME Text Editor asks for files over D-Bus, and the portal has the picker ask.
        name: "lxqt-portal",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        gtk: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            // The terminal's button in the panel.
            Point(50, 784),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys("e c h o spc d i s k shift-dot a dot t x t ret"),
            Keys("g n o m e minus t e x t minus e d i t o r ret"),
            Pixel(800, 400, 0xff_ff_ff),
            Keys("ctrl-o"),
            Pixel(825, 575, 0x30_61_bf),
            Keys("a dot t x t ret"),
            Pixel(825, 575, 0xff_ff_ff),
            // It has a place already, so nobody is asked.
            Pause(2000),
            Keys("o l d spc ctrl-s"),
            Pause(2000),
            Keys("n e w spc ctrl-shift-s"),
            Pixel(825, 575, 0x30_61_bf),
            // Only the part before the dot is selected.
            Keys("b ret"),
            Pixel(825, 575, 0xff_ff_ff),
            Pause(2000),
            Keys("ctrl-o"),
            Pixel(825, 575, 0x30_61_bf),
            Keys("esc"),
            Pixel(825, 575, 0xff_ff_ff),
            Keys("ctrl-q"),
            // The shell asks again once it ended.
            Konsole(133, 139, "> _"),
            Keys("c a t spc a dot t x t spc b dot t x t ret"),
            Konsole(133, 139, "\nold disk\nold new disk\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // Its page of default programs has only that list, and not the directory around it.
        name: "lxqt-associations",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Keys("meta_l-ret"),
            Konsole(133, 139, "> _"),
            Keys("alt-f2"),
            Pixel(640, 384, 0xff_ff_ff),
            Keys("f i l e spc a s s o c"),
            Pause(3000),
            // The first is to run what was typed.
            Keys("down ret"),
            Log("launcher: started lxqt-config-file-associations"),
            Pixel(500, 500, 0xff_ff_ff),
            // Some program for mail, which has none.
            Point(527, 223),
            Button(true),
            Button(false),
            Pixel(500, 500, 0xec_ec_ec),
            Point(842, 445),
            Button(true),
            Button(false),
            Pixel(700, 500, 0xff_ff_ff),
            // One of the list, no matter which.
            Point(539, 450),
            Button(true),
            Button(false),
            Pause(1000),
            Point(694, 582),
            Button(true),
            Button(false),
            Pause(2000),
            Point(300, 620),
            Button(true),
            Button(false),
            Keys("c a t spc dot c o n f i g slash m i m e a p p s dot l i s t ret"),
            Konsole(133, 139, "\nx-scheme-handler/mailto="),
            // Its button to reset, which also has to write that file.
            Point(420, 784),
            Button(true),
            Button(false),
            Pause(2000),
            Point(390, 574),
            Button(true),
            Button(false),
            Pause(2000),
            Point(300, 620),
            Button(true),
            Button(false),
            Keys("c l e a r ret"),
            Keys(
                "w c spc minus c spc shift-comma spc dot c o n f i g slash m i m e a p p s dot l i s t ret",
            ),
            Konsole(133, 139, "\n0\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "lxqt-files",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["featherpad"],
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            // The text editor, which isn't in the image.
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash f e a t h e r p a d dot h a t p a k ret",
            ),
            Konsole(
                133,
                139,
                "Installed featherpad 1.6.4. Type featherpad to start it",
            ),
            Keys("e x i t ret"),
            Log("launcher: konsole ended"),
            // The panel looks for new programs about once a second.
            Pause(5000),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(398, 320),
            Button(true),
            Button(false),
            Pixel(470, 320, 0x3c_8c_e6),
            Pause(1000),
            Point(108, 321),
            Button(true),
            Button(false),
            Log("launcher: started featherpad"),
            Pixel(800, 400, 0xff_ff_ff),
            Keys("s a v e d ctrl-s"),
            // Qt's dialog is the file picker. The button at the end is its own.
            Pixel(825, 575, 0x30_61_bf),
            Keys("o n e dot t x t ret"),
            // A shell sees what it saved, and makes a file to open.
            Pixel(825, 575, 0xff_ff_ff),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            // The first favorite is chosen once they're there.
            Pixel(250, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys(
                "c a t spc o n e dot t x t semicolon e c h o spc o l d shift-dot t w o dot t x t ret",
            ),
            Konsole(133, 139, "\nsaved\n"),
            Keys("e x i t ret"),
            Pixel(800, 400, 0xff_ff_ff),
            Keys("ctrl-o"),
            Pixel(825, 575, 0x30_61_bf),
            Keys("t w o dot t x t ret"),
            Pixel(825, 575, 0xff_ff_ff),
            // This one has a place already, so nobody is asked again.
            Keys("n o t spc ctrl-s"),
            Pause(2000),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            // The first favorite is chosen once they're there.
            Pixel(250, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys("c a t spc t w o dot t x t ret"),
            Konsole(133, 139, "\nnot old\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // LXQt's notifications, asked for over the bus by their page in the settings.
        name: "lxqt-notifications",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(396, 731),
            Button(true),
            Button(false),
            Log("launcher: started lxqt-config"),
            Pixel(354, 236, 0x3d_ae_e9),
            Point(648, 246),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Log("launcher: started lxqt-config-notificationd"),
            Pixel(407, 251, 0x47_93_e8),
            Point(458, 307),
            Button(true),
            Button(false),
            Pixel(407, 307, 0x47_93_e8),
            Point(699, 507),
            Button(true),
            Button(false),
            // In the corner, in front of the wallpaper.
            Pixel(1240, 745, 0xef_ef_ef),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "lxqt",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            // The panel, and then the terminal among the favorites in its menu.
            Pixel(900, 790, 0xd8_d8_d8),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            // Its icon.
            Pixel(50, 294, 0x3a_40_42),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys("e c h o spc minus n spc h i ret"),
            Konsole(133, 139, "\nhi"),
            // Another tab has a shell of its own, and the bar with both is above it.
            Keys("ctrl-shift-t"),
            Konsole(133, 171, "> _"),
            Keys("e c h o spc t w o semicolon spc c a t ret"),
            Konsole(133, 171, "\ntwo\n_"),
            Keys("ctrl-c"),
            Konsole(133, 171, "> _"),
            Keys("e x i t ret"),
            Konsole(133, 139, "\nhi"),
            // The launcher knows the browser from the settings.
            Keys(
                "ret c l e a r semicolon e c h o spc shift-4 shift-b shift-r shift-o shift-w shift-s shift-e shift-r ret",
            ),
            Konsole(133, 139, "netsurf\n"),
            // A shell can open a terminal too, which ends with the shell in it.
            Keys("k o n s o l e semicolon e c h o spc e n d minus shift-4 s t a t u s ret"),
            Konsole(165, 171, "> _"),
            // Its shell can still reach what asks about permissions.
            Keys("p e r m i s s i o n s ret"),
            Konsole(165, 171, "no downloaded program asked"),
            Keys("e x i t spc 3 ret"),
            Konsole(133, 139, "\nend-0"),
            // The browser, from its category in the menu.
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(380, 394),
            Button(true),
            Button(false),
            Pixel(470, 394, 0x3c_8c_e6),
            // Only the favorites have a second line.
            Pixel(55, 320, 0xef_ef_ef),
            Point(80, 284),
            Button(true),
            Button(false),
            Log("launcher: started netsurf"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // A new user with an encrypted home gets the whole desktop, and so does the first one again.
    Test {
        name: "lxqt-login",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        output: &[
            "init: me logs out",
            "init: bob is logged in",
            "home: opened the one of bob",
            "init: bob logs out",
            "init: home finished: nobody is logged in",
            "accounts: the home of me is encrypted",
            "init: me is logged in",
        ],
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Pixel(58, 52, 0x3d_ae_e9),
            Point(50, 784),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys("u s e r spc a d d spc b o b ret"),
            // Whoever adds users needs a password.
            Konsole(133, 139, "New password: _"),
            Keys("m e 1 ret"),
            Konsole(133, 139, "The same again: _"),
            Keys("m e 1 ret"),
            Konsole(133, 139, "New password (empty for none): _"),
            Keys("h i 1 ret"),
            Konsole(133, 139, "The same again: _"),
            Keys("h i 1 ret"),
            // The test can't read the terminal once it scrolled.
            Pause(5000),
            Keys("c l e a r ret"),
            Konsole(133, 139, "> _"),
            Keys("l o g o u t ret"),
            // The blue button, once it stopped moving. The other user is the second one.
            Pixel(520, 460, 0x40_78_e8),
            Keys("right"),
            Pixel(655, 303, 0xcc_6b_3d),
            Keys("h i 1 ret"),
            // The panel, and the home folder on the desktop.
            Pixel(900, 790, 0xd8_d8_d8),
            Pixel(58, 52, 0x3d_ae_e9),
            Point(50, 784),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys("p w d ret"),
            Konsole(133, 139, "\n/var/home/bob\n"),
            Keys("l o g o u t ret"),
            Pixel(520, 460, 0x40_78_e8),
            Keys("m e 1 ret"),
            // The home gets encrypted first.
            Pixel(900, 790, 0xd8_d8_d8),
            Pixel(58, 52, 0x3d_ae_e9),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // The file manager draws the desktop, and sees new files without being told.
    Test {
        name: "lxqt-desktop",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            // The home folder.
            Pixel(58, 52, 0x3d_ae_e9),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys(
                "c p spc slash u s r slash s h a r e slash a p p l i c a t i o n s slash n e t s u r f dot d e s k t o p spc shift-d e s k t o p ret",
            ),
            Pixel(62, 140, 0x1e_98_d8),
            Point(69, 140),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            // It asks first, and Enter means yes.
            Pixel(700, 400, 0xef_ef_ef),
            Keys("ret"),
            Log("launcher: started netsurf"),
            // A second one asks the first for a window, and ends.
            Point(69, 45),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Log("launcher: started pcmanfm-qt"),
            Pixel(450, 276, 0x3c_8c_e6),
            Log("launcher: pcmanfm-qt ended"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // The file manager hands over a document to the program for it, and nothing else.
    Test {
        // From a folder's menu in the file manager.
        name: "lxqt-terminal",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Pixel(58, 52, 0x3d_ae_e9),
            Point(69, 45),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Pixel(450, 276, 0x3c_8c_e6),
            // The icon of ~/Desktop, and its menu in front of that.
            Pixel(520, 268, 0x21_a0_a9),
            Point(532, 282),
            RightButton(true),
            RightButton(false),
            Pixel(536, 290, 0xff_ff_ff),
            Point(612, 390),
            Button(true),
            Button(false),
            Log("launcher: started konsole"),
            // The prompt says it too, but in green, which this can't read.
            Konsole(133, 139, "> _"),
            Keys("p w d ret"),
            Konsole(133, 139, "\n/var/home/me/Desktop\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "lxqt-open",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["featherpad"],
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Pixel(58, 52, 0x3d_ae_e9),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            // It isn't in the image. Nothing else opens text, so nobody has to choose it.
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash f e a t h e r p a d dot h a t p a k ret",
            ),
            Konsole(
                133,
                139,
                "Installed featherpad 1.6.4. Type featherpad to start it",
            ),
            Keys(
                "c l e a r semicolon spc e c h o spc o l d spc shift-dot spc shift-d e s k t o p slash n o t e s dot t x t ret",
            ),
            Pixel(62, 160, 0xef_ef_ef),
            Point(69, 150),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Log("launcher: started featherpad"),
            Pixel(800, 400, 0xff_ff_ff),
            // Its button to load the file again, once it has one.
            Pixel(480, 183, 0x00_00_00),
            Keys("n o t spc ctrl-s"),
            Pause(2000),
            Keys("ctrl-q"),
            Log("launcher: featherpad ended"),
            Keys("c a t spc shift-d e s k t o p slash n o t e s dot t x t ret"),
            Konsole(133, 139, "\nnot old\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // One of our own programs that isn't in the image, from its file to playing it.
    Test {
        name: "lxqt-gottet",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["gottet"],
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash g o t t e t dot h a t p a k ret",
            ),
            Konsole(133, 139, "Installed gottet 1.2.8. Type gottet to start it"),
            // The panel looks for new programs about once a second.
            Pause(5000),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(386, 394),
            Button(true),
            Button(false),
            Pixel(470, 394, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Log("launcher: started gottet"),
            // It asks for nothing. The message is over the empty board until the game starts.
            Pixel(500, 425, 0xc8_c8_c8),
            Point(575, 500),
            Button(true),
            Button(false),
            Keys("left left spc right right spc spc"),
            Pixel(500, 425, 0x00_00_00),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // A program that the user installs is in the menu right away, and an update keeps what the
    // user allowed.
    Test {
        // Alt+F2 opens the runner, which starts programs and calculates. Super+Enter is for
        // terminals.
        name: "lxqt-runner",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["featherpad"],
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Keys("meta_l-ret"),
            Konsole(133, 139, "> _"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash f e a t h e r p a d dot h a t p a k ret",
            ),
            Konsole(
                133,
                139,
                "Installed featherpad 1.6.4. Type featherpad to start it",
            ),
            Keys("e x i t ret"),
            Log("launcher: konsole ended"),
            // White is the field to type in.
            Keys("alt-f2"),
            Pixel(640, 384, 0xff_ff_ff),
            Keys("equal 6 shift-8 7"),
            Pause(1500),
            Keys("ret"),
            Pause(1500),
            Keys("alt-f2"),
            Pixel(640, 384, 0xff_ff_ff),
            Keys("f e a t h e r"),
            Pause(1500),
            Keys("ret"),
            Log("launcher: started featherpad"),
            Log("launcher: lxqt-runner ended"),
            Pixel(800, 400, 0xff_ff_ff),
            // It takes no keys right away.
            Pause(2000),
            Keys("ctrl-q"),
            Log("launcher: featherpad ended"),
            Keys("meta_l-ret"),
            Konsole(133, 139, "> _"),
            // What fish colors can't be read here.
            Keys("e c h o spc ctrl-shift-v ret"),
            Konsole(133, 139, "\n42\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // A double click on a `.hatpak` shows what it is, and Enter installs and opens it. One that
    // is damaged gets no further.
    Test {
        name: "lxqt-install",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Pixel(58, 52, 0x3d_ae_e9),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys(
                "c d spc shift-d e s k t o p semicolon spc c u r l spc minus s spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash d a m a g e d dot h a t p a k spc shift-dot spc a dot h a t p a k semicolon spc c u r l spc minus s spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash p r o g r a m s slash j u m p minus 1 dot h a t p a k spc shift-dot spc b dot h a t p a k ret",
            ),
            // The home folder comes after both.
            Pixel(58, 270, 0x3d_ae_e9),
            Point(69, 45),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Log("launcher: started install-hatpak"),
            // The window, and then what it says.
            Pixel(600, 480, 0xef_ef_ef),
            Pixel(508, 303, 0x00_00_00),
            Keys("esc"),
            Log("launcher: install-hatpak ended"),
            Point(69, 155),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Log("launcher: started install-hatpak"),
            // The border of the button.
            Pixel(813, 489, 0x5a_9e_e6),
            Keys("ret"),
            // It says that it's done, and the button is now for opening it.
            Pixel(507, 447, 0x00_00_00),
            Pixel(813, 489, 0x5a_9e_e6),
            Keys("ret"),
            Log("launcher: started jump"),
            Log("launcher: install-hatpak ended"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "lxqt-hatpak",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            // It came by itself, for everyone. Only the user's yes changes that.
            Log("hatpaks: Installed skip 1. Type skip to start it"),
            Keys("c l e a r semicolon spc h a t p a k spc i n s t a l l spc s k i p ret"),
            Konsole(133, 139, "Everyone has skip already"),
            Keys("c l e a r semicolon spc h a t p a k spc r e m o v e spc s k i p ret"),
            Konsole(133, 139, "New password: _"),
            Keys("m e 1 ret"),
            Konsole(133, 139, "The same again: _"),
            Keys("m e 1 ret"),
            Konsole(133, 139, "Removed skip"),
            Keys("c l e a r semicolon spc h a t p a k spc i n s t a l l spc s k i p ret"),
            Konsole(133, 139, "2) everyone"),
            Keys("2 ret"),
            Konsole(133, 139, "Your password: _"),
            Keys("m e 1 ret"),
            Konsole(133, 139, "Installed skip 1"),
            Keys("c l e a r semicolon spc h a t p a k spc l i s t ret"),
            Konsole(133, 139, "for everyone"),
            Keys("c l e a r ret"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash p r o g r a m s slash j u m p minus 1 dot h a t p a k ret",
            ),
            Konsole(133, 139, "Installed jump 1. Type jump to start it"),
            // People can choose it as their browser, which programs that start after that see.
            Keys(
                "p r i n t f spc apostrophe bracket_left shift-d e f a u l t spc shift-a p p l i c a t i o n s bracket_right backslash n x minus s c h e m e minus h a n d l e r slash h t t p equal h a t p a k minus j u m p dot d e s k t o p backslash n apostrophe spc shift-dot spc shift-grave_accent slash dot c o n f i g slash m i m e a p p s dot l i s t semicolon spc e x i t ret",
            ),
            Log("launcher: konsole ended"),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys("e c h o spc shift-4 shift-b shift-r shift-o shift-w shift-s shift-e shift-r ret"),
            Konsole(133, 139, "\njump\n"),
            Keys(
                "m k d i r spc shift-d semicolon spc e c h o spc y e s spc shift-dot spc shift-d slash l semicolon spc h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash h o p minus 1 dot h a t p a k semicolon spc c l e a r ret",
            ),
            Keys(
                "e c h o spc apostrophe r e a d spc y spc shift-comma spc shift-d slash l semicolon spc e c h o spc shift-4 y apostrophe spc shift-backslash spc h o p ret",
            ),
            // The question comes once it opens the file, and not before.
            Pixel(678, 458, 0x1a_1a_1a),
            Keys("tab ret"),
            Konsole(133, 139, "yes\n"),
            // The new version is by the same people, so it still may.
            Keys(
                "h a t p a k spc u p d a t e semicolon spc c l e a r semicolon spc e c h o spc apostrophe r e a d spc y spc shift-comma spc shift-d slash l semicolon spc e c h o spc a g a i n spc shift-4 y apostrophe spc shift-backslash spc h o p semicolon spc p e r m i s s i o n s ret",
            ),
            Konsole(
                133,
                139,
                // Konsole draws the two slashes as one.
                "again yes\nhop     yes     https:",
            ),
            // Nothing remembers a program whose data the user deleted.
            Keys(
                "c l e a r semicolon spc h a t p a k spc r e m o v e spc minus minus d e l e t e minus d a t a spc h o p semicolon spc p e r m i s s i o n s ret",
            ),
            Konsole(133, 139, "Deleted what hop saved\nno downloaded program"),
            // The panel looks for new programs about once a second.
            Pause(5000),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            // Among the games, it's the first.
            Point(386, 394),
            Button(true),
            Button(false),
            Pixel(470, 394, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            // It asks for the internet only when it uses that.
            Log("launcher: started jump"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "kde",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        services: Some(kde::SERVICES),
        plasma_bus: true,
        steps: &[
            Log("init: launcher is ready"),
            // The panel, and the start menu, which KWin puts above its button.
            Pixel(800, 770, 0xcf_dd_ea),
            // QEMU can also say how far the mouse moved, while it still has the absolute one.
            Point(31, 700),
            Move(0, 72),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xdf_e6_ed),
            Button(true),
            Button(false),
            // The wallpaper again.
            Pixel(600, 606, 0x84_b0_da),
            // Dolphin's title bar, which KWin draws, and its list of files.
            Point(139, 772),
            Button(true),
            Button(false),
            Log("launcher: started dolphin"),
            Pixel(330, 110, 0xef_f0_f1),
            Pixel(700, 400, 0xff_ff_ff),
            // The terminal is in the menu, below "System".
            Point(31, 772),
            // The mouse comes from Dolphin's button, whose preview may be about to open.
            Pause(1000),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xf2_f2_f3),
            Point(80, 403),
            Button(true),
            Button(false),
            // Its picture is there before the list takes clicks, so wait until the mouse lights
            // it up.
            Pixel(262, 345, 0x3b_42_44),
            Pause(1000),
            Point(320, 330),
            Pause(200),
            Point(330, 334),
            Pixel(570, 335, 0xbb_dd_ef),
            Button(true),
            Button(false),
            Konsole(133, 133, "> _"),
            Keys("e c h o spc minus n spc h i ret"),
            Konsole(133, 133, "\nhi"),
            // With Plasma's own rights on the bus, and with those for all of it.
            Keys("p l a s m a minus b u s semicolon spc a n y minus b u s ret"),
            Konsole(
                133,
                133,
                "nobody types for you\nrunCommand: ServiceUnknown\nsendText: ServiceUnknown\nconnectToEIS: UnknownObject\nWatchKeyboard: AccessDenied\nnobody types for you\n",
            ),
            // KDE asks, over everything, and takes the keys once it is ready. Escape is no answer.
            Keys(
                "m k d i r spc shift-d semicolon spc e c h o spc y e s spc shift-dot spc shift-d slash l semicolon spc c a t spc slash u s r slash b i n slash c a t spc shift-dot spc c a t semicolon spc e c h o spc apostrophe d i r e c t o r y spc shift-grave_accent slash shift-d apostrophe spc shift-dot spc c a t dot n e e d s ret",
            ),
            Keys("c l e a r semicolon spc dot slash c a t spc shift-d slash l ret"),
            Pixel(520, 440, 0xff_ff_ff),
            Pause(2000),
            Keys("esc"),
            Konsole(133, 133, "cat: D/l: Permission denied\n"),
            Keys("up ret"),
            Pixel(520, 440, 0xff_ff_ff),
            Pause(2000),
            Keys("tab ret"),
            Konsole(133, 133, "yes\n"),
            // System Settings, which opens with its first page.
            Point(85, 772),
            Button(true),
            Button(false),
            Log("launcher: started systemsettings"),
            Pixel(420, 130, 0x3d_ae_e9),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // KDE's own window for files, for a program in the terminal. That only gets what is picked.
    Test {
        name: "kde-picker",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        services: Some(kde::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(800, 770, 0xcf_dd_ea),
            // Konsole, from the menu, as above.
            Point(31, 772),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xdf_e6_ed),
            Point(80, 403),
            Button(true),
            Button(false),
            Pause(3000),
            Point(320, 330),
            Pause(200),
            Point(330, 334),
            Pause(500),
            Button(true),
            Button(false),
            Konsole(133, 133, "> _"),
            Keys("m k d i r spc shift-d semicolon e c h o spc t w o spc shift-dot shift-d slash b"),
            Keys("semicolon n a n o ret"),
            Konsole(133, 133, " Write Out"),
            Keys("o n e ctrl-o shift-d slash c ret"),
            // The window starts in the directory, and has the name.
            Pixel(700, 450, 0xff_ff_ff),
            Pause(1000),
            Keys("ret"),
            Pixel(700, 450, 0x23_26_27),
            // Another file, by its name in the same directory.
            Keys("ctrl-r shift-d slash x ret"),
            Pixel(700, 450, 0xff_ff_ff),
            Pause(1000),
            Keys("b ret"),
            Pixel(700, 450, 0x23_26_27),
            // The letter "t" of "onetwo", which is half from this file.
            Pixel(163, 167, 0xec_ec_ec),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // Dolphin's "Open Terminal Here", in a directory other than the one where terminals start, and
    // folders on the desktop.
    Test {
        name: "kde-terminal",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        services: Some(kde::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(800, 770, 0xcf_dd_ea),
            Point(139, 772),
            Button(true),
            Button(false),
            Log("launcher: started dolphin"),
            Pixel(330, 110, 0xef_f0_f1),
            Pixel(700, 400, 0xff_ff_ff),
            // "Desktop" in the places on the left, until it's the current one.
            Point(315, 249),
            Button(true),
            Button(false),
            Pixel(390, 212, 0xef_f0_f1),
            Pixel(390, 242, 0xd8_ef_ff),
            Keys("shift-f4"),
            Log("launcher: started konsole"),
            Konsole(133, 133, "> _"),
            Keys("p w d ret"),
            Konsole(133, 133, "\n/var/home/me/Desktop\n"),
            // A double click on a folder on the desktop shows that one, and not the home.
            Keys("m k d i r spc a semicolon spc e x i t ret"),
            Log("launcher: konsole ended"),
            Keys("ctrl-q"),
            Log("launcher: dolphin ended"),
            // Plasma looks for new files about once a second.
            Pause(4000),
            Point(57, 40),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Pixel(330, 110, 0xef_f0_f1),
            Pixel(700, 400, 0xff_ff_ff),
            Pause(3000),
            Keys("shift-f4"),
            Konsole(133, 133, "> _"),
            Keys("p w d ret"),
            Konsole(133, 133, "\n/var/home/me/Desktop/a\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // Asks sessiond as a program would, and then with the button in the panel's menu, which Qt
    // does.
    Test {
        name: "lxqt-sessiond",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        bus_test: true,
        services: Some(lxqt::SERVICES),
        output: &[
            "sessiond: a program logs the user out",
            "sessiond: a program restarts the computer",
            "sessiond: a program turns the computer off",
            "init: disk finished: the computer turns off",
        ],
        reboots: true,
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            Keys("s e s s i o n minus t e s t ret"),
            Konsole(133, 139, "all as expected"),
            // The menu of the button is above it, with room for "Logout" at its end.
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(471, 731),
            Button(true),
            Button(false),
            Pixel(540, 700, 0xef_ef_ef),
            Point(505, 695),
            Button(true),
            Button(false),
            Log("init: me logs out"),
            Pixel(520, 460, 0x40_78_e8),
            Keys("ret"),
            Pixel(900, 790, 0xd8_d8_d8),
            // The first is "Reboot".
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(471, 731),
            Button(true),
            Button(false),
            Pixel(540, 700, 0xef_ef_ef),
            Point(505, 643),
            Button(true),
            Button(false),
            Log("init: restarting the computer\r\nMinux "),
            Pixel(900, 790, 0xd8_d8_d8),
            // And then "Shutdown". QEMU ends with that.
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(471, 731),
            Button(true),
            Button(false),
            Pixel(540, 700, 0xef_ef_ef),
            Point(505, 669),
            Button(true),
            Button(false),
        ],
        ..Test::AS_RUN
    },
    // The icon for the home opens without a question, and stays away once it's deleted.
    Test {
        name: "lxqt-home",
        options: WESTON_OPTIONS,
        old_icon: true,
        absolute_mouse: true,
        slow: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Pixel(58, 52, 0x3d_ae_e9),
            Point(58, 52),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            // The list of files in the new window.
            Pixel(700, 500, 0xff_ff_ff),
            Keys("alt-f4"),
            Pause(2000),
            Point(58, 52),
            Button(true),
            Button(false),
            // There is no trash, so it asks.
            Keys("delete"),
            Pause(2000),
            Point(677, 424),
            Button(true),
            Button(false),
            Pause(2000),
            // The terminal's button in the panel.
            Point(50, 784),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            // The next start doesn't bring it back.
            Keys("s e r v i c e spc r e s t a r t spc p c m a n f m minus q t ret"),
            Pause(5000),
            Keys("c o u n t spc shift-d e s k t o p slash shift-8 ret"),
            Konsole(133, 139, "\n0\n"),
            Keys("l s spc dot l o c a l slash s t a t e ret"),
            Konsole(133, 139, "\nhome-icon-made\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // Dragging a file to a window gives that program this one file, and only once people let go
    // there. Kate has no files of the user otherwise.
    Test {
        name: "kde-drop",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["kate"],
        absolute_mouse: true,
        slow: true,
        services: Some(kde::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            // The terminal, in the start menu below "System".
            Pixel(800, 770, 0xcf_dd_ea),
            Point(31, 772),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xdf_e6_ed),
            Point(80, 403),
            Button(true),
            Button(false),
            Pixel(262, 345, 0x3b_42_44),
            Pause(1000),
            Point(320, 330),
            Pause(200),
            Point(330, 334),
            Pixel(640, 335, 0xae_d5_eb),
            Button(true),
            Button(false),
            Konsole(133, 133, "> _"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash k a t e dot h a t p a k ret",
            ),
            Konsole(133, 133, "Type kate to start it"),
            Keys(
                "e c h o spc t w o spc shift-dot spc shift-d e s k t o p slash 2 dot t x t semicolon spc c l e a r semicolon spc k a t e semicolon spc c a t spc shift-d e s k t o p slash 2 dot t x t ret",
            ),
            // The file on the desktop, and Kate's window in front of the terminal.
            Pixel(57, 20, 0xf1_f1_f1),
            Pixel(700, 137, 0xef_f0_f1),
            Pause(3000),
            // Straight to Kate: a window that the mouse rests on during a drag comes to the front.
            Point(53, 40),
            Pause(300),
            Point(57, 40),
            Pause(500),
            Button(true),
            Pause(400),
            Point(65, 60),
            Pause(200),
            Point(80, 90),
            Pause(200),
            Point(590, 440),
            Pause(500),
            Point(600, 450),
            Pause(1500),
            Button(false),
            // Its tab. Kate can change the file as well.
            Pixel(450, 228, 0x3d_ae_e9),
            Pause(1000),
            Keys("o h spc ctrl-s"),
            Pause(2000),
            Keys("ctrl-q"),
            Konsole(133, 133, "oh two"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // KDE's own programs from their hatpaks. A double click hands them that one file, and for one
    // that nothing opens, KDE asks.
    Test {
        name: "kde-programs",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["kcalc", "kate", "gwenview"],
        absolute_mouse: true,
        slow: true,
        services: Some(kde::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            // The terminal, in the start menu below "System".
            Pixel(800, 770, 0xcf_dd_ea),
            Point(31, 772),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xdf_e6_ed),
            Point(80, 403),
            Button(true),
            Button(false),
            Pixel(262, 345, 0x3b_42_44),
            Pause(1000),
            Point(320, 330),
            Pause(200),
            Point(330, 334),
            Pixel(640, 335, 0xae_d5_eb),
            Button(true),
            Button(false),
            Konsole(133, 133, "> _"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash k c a l c dot h a t p a k ret",
            ),
            Konsole(133, 133, "Type kcalc to start it"),
            Keys(
                "c l e a r semicolon spc h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash k a t e dot h a t p a k ret",
            ),
            Konsole(133, 133, "Type kate to start it"),
            Keys(
                "c l e a r semicolon spc h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash g w e n v i e w dot h a t p a k ret",
            ),
            Konsole(133, 133, "Type gwenview to start it"),
            Keys("c l e a r semicolon spc k c a l c ret"),
            Pixel(400, 624, 0xef_f0_f1),
            Keys("6 asterisk 7 ret"),
            Pause(1000),
            Keys("ctrl-q"),
            Konsole(133, 133, "> _"),
            Keys(
                "c l e a r semicolon spc e c h o spc h i spc shift-dot spc shift-d e s k t o p slash 6 7 dot t x t semicolon spc c p spc slash u s r slash s h a r e slash n e t s u r f slash n e t s u r f dot p n g spc shift-d e s k t o p slash p dot p n g ret",
            ),
            // Plasma looks for new files about once a second.
            Pause(4000),
            // The new text, on the desktop beside the terminal.
            Point(57, 40),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Log("launcher: started kate"),
            Pixel(640, 500, 0xff_ff_ff),
            Pause(1000),
            Keys("o h spc ctrl-s"),
            Pause(2000),
            Keys("ctrl-q"),
            Log("launcher: kate ended"),
            Point(640, 600),
            Button(true),
            Button(false),
            Keys(
                "c l e a r semicolon spc c a t spc shift-d e s k t o p slash 6 7 dot t x t semicolon spc r m spc shift-d e s k t o p slash 6 7 dot t x t semicolon spc p r i n t f spc apostrophe backslash 0 apostrophe spc shift-dot spc shift-d e s k t o p slash a dot z z z ret",
            ),
            Konsole(133, 133, "oh hi\n"),
            Pause(4000),
            // KDE's own question for what nobody opens.
            Point(57, 40),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Pixel(640, 400, 0xff_ff_ff),
            Keys("esc"),
            Pixel(640, 400, 0x23_26_27),
            // Dolphin, and in there the desktop with the picture, which comes second.
            Point(139, 769),
            Button(true),
            Button(false),
            Log("launcher: started dolphin"),
            Pixel(700, 400, 0xff_ff_ff),
            Pause(3000),
            Point(315, 249),
            Button(true),
            Button(false),
            Pause(4000),
            Point(628, 220),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Log("launcher: started gwenview"),
            // NetSurf's logo.
            Pixel(500, 360, 0x3f_6e_ff),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // A double click on a song plays it, with its tones on the right sides, and without a question
    // about the Music folder.
    Test {
        name: "kde-music",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["elisa"],
        sound: Sound::Tones([480.0, 960.0]),
        absolute_mouse: true,
        slow: true,
        services: Some(kde::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            // The terminal, in the start menu below "System".
            Pixel(800, 770, 0xcf_dd_ea),
            Point(31, 772),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xdf_e6_ed),
            Point(80, 403),
            Button(true),
            Button(false),
            Pixel(262, 345, 0x3b_42_44),
            Pause(1000),
            Point(320, 330),
            Pause(200),
            Point(330, 334),
            Pixel(640, 335, 0xae_d5_eb),
            Button(true),
            Button(false),
            Konsole(133, 133, "> _"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash e l i s a dot h a t p a k ret",
            ),
            Konsole(133, 133, "Type elisa to start it"),
            Keys(
                "c l e a r semicolon spc c u r l spc minus s spc minus o spc shift-d e s k t o p slash s o n g dot m p 3 spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash s o n g dot m p 3 ret",
            ),
            // Plasma looks for new files about once a second.
            Pause(4000),
            Point(57, 40),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Log("launcher: started elisa"),
            // The song's cover, bright because no question is over it.
            Pixel(340, 100, 0x89_29_e0),
            // All of the song, and time to start.
            Pause(20_000),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // A double click on a video opens it in Kdenlive, which shows it without a graphics card.
    Test {
        name: "kde-video",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["kdenlive"],
        absolute_mouse: true,
        slow: true,
        services: Some(kde::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            // The terminal, in the start menu below "System".
            Pixel(800, 770, 0xcf_dd_ea),
            Point(31, 772),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xdf_e6_ed),
            Point(80, 403),
            Button(true),
            Button(false),
            Pixel(262, 345, 0x3b_42_44),
            Pause(1000),
            Point(320, 330),
            Pause(200),
            Point(330, 334),
            Pixel(640, 335, 0xae_d5_eb),
            Button(true),
            Button(false),
            Konsole(133, 133, "> _"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash k d e n l i v e dot h a t p a k ret",
            ),
            Konsole(133, 133, "Type kdenlive to start it"),
            Keys(
                "c l e a r semicolon spc c u r l spc minus s spc minus o spc shift-d e s k t o p slash c l i p dot m p 4 spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash c l i p dot m p 4 ret",
            ),
            // The file on the desktop.
            Pixel(48, 46, 0x4d_ae_eb),
            Pause(2000),
            Point(57, 40),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Log("launcher: started kdenlive"),
            // The preview shows the clip, and Kdenlive asks whether the project should get its
            // size.
            Pixel(560, 250, 0xb2_18_8c),
            Pause(3000),
            Point(690, 421),
            Button(true),
            Button(false),
            // Now with the clip's own color.
            Pixel(560, 250, 0xc0_31_91),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "kde-hatpak",
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        absolute_mouse: true,
        slow: true,
        services: Some(kde::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            // The terminal, in the start menu below "System".
            Pixel(800, 770, 0xcf_dd_ea),
            Point(31, 772),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xdf_e6_ed),
            Point(80, 403),
            Button(true),
            Button(false),
            Pixel(262, 345, 0x3b_42_44),
            Pause(1000),
            Point(320, 330),
            Pause(200),
            Point(330, 334),
            Pixel(640, 335, 0xae_d5_eb),
            Button(true),
            Button(false),
            Konsole(133, 133, "> _"),
            // It came by itself.
            Log("hatpaks: Installed skip 1. Type skip to start it"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash p r o g r a m s slash j u m p minus 1 dot h a t p a k ret",
            ),
            Konsole(133, 133, "Installed jump 1. Type jump to start it"),
            // Plasma looks for new programs every few seconds.
            Pause(5000),
            Point(31, 772),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xd0_d1_d2),
            // It's the only game, so without it "Internet" would be here.
            Point(73, 369),
            Button(true),
            Button(false),
            // What says that it's new.
            Pixel(640, 285, 0xc7_e3_d4),
            Pause(1000),
            Point(320, 280),
            Pause(200),
            Point(330, 286),
            Pause(500),
            Button(true),
            Button(false),
            Log("launcher: started jump"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // SDDM's login screen, with a wrong password and the right one.
        name: "kde-login",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        services: Some(kde::SERVICES),
        output: &[
            "init: me logs out",
            "accounts: wrong password for bob",
            "init: bob is logged in",
        ],
        steps: &[
            Log("init: launcher is ready"),
            Pixel(800, 770, 0xcf_dd_ea),
            // The start menu lets the colors behind it through, so Dolphin goes there first, as
            // in the test above.
            Point(139, 772),
            Button(true),
            Button(false),
            Log("launcher: started dolphin"),
            Pixel(330, 110, 0xef_f0_f1),
            Pixel(700, 400, 0xff_ff_ff),
            // The terminal, below "System".
            Point(31, 772),
            // The mouse comes from Dolphin's button, whose preview may be about to open.
            Pause(1000),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xf2_f2_f3),
            Point(80, 403),
            Button(true),
            Button(false),
            Pixel(262, 345, 0x3b_42_44),
            Pause(1000),
            Point(320, 330),
            Pause(200),
            Point(330, 334),
            Pixel(560, 335, 0xbb_dd_ef),
            Button(true),
            Button(false),
            Konsole(133, 133, "> _"),
            Keys("u s e r spc a d d spc b o b ret"),
            Konsole(133, 133, "New password: _"),
            Keys("m e 1 ret"),
            Konsole(133, 133, "The same again: _"),
            Keys("m e 1 ret"),
            Konsole(133, 133, "New password (empty for none): _"),
            Keys("h i 1 ret"),
            Konsole(133, 133, "The same again: _"),
            Keys("h i 1 ret"),
            // The test can't read the terminal once it scrolled.
            Pause(5000),
            Keys("c l e a r ret"),
            Konsole(133, 133, "> _"),
            Keys("l o g o u t ret"),
            Log("GREETER: Adding view"),
            Pixel(700, 476, 0xff_ff_ff),
            // A larger window: the wallpaper has to fill it too.
            Resize(1920, 1080),
            Size(1920, 1080),
            Pixel(1900, 1060, 0x45_6d_8e),
            Resize(1280, 800),
            Size(1280, 800),
            // Where the password goes.
            Pixel(700, 476, 0xff_ff_ff),
            Pause(2000),
            Keys("n o ret"),
            Log("accounts: wrong password for bob"),
            Pause(3000),
            Keys("h i 1 ret"),
            Log("init: bob is logged in"),
            Pixel(800, 770, 0xcf_dd_ea),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // The parts of Plasma that search, and what comes before the desktop.
    Test {
        name: "kde-parts",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        network: Wire::Fake,
        trusts_fake: true,
        services: Some(kde::SERVICES),
        hatpaks: true,
        steps: &[
            // KDE's own splash screen, until the desktop is there.
            Pixel(680, 371, 0xef_f0_f1),
            Pixel(640, 460, 0xa8_cb_da),
            Pixel(800, 770, 0xcf_dd_ea),
            // The start menu finds programs, and starts them.
            Point(31, 772),
            Button(true),
            Button(false),
            Pixel(600, 606, 0xdf_e6_ed),
            // It takes keys a bit later than it's there.
            Pause(6000),
            Keys("k o n s o l e"),
            Pause(6000),
            Keys("ret"),
            Log("launcher: started konsole"),
            Konsole(133, 133, "> _"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash p r o g r a m s slash j u m p minus 1 dot h a t p a k ret",
            ),
            Konsole(133, 133, "Installed jump 1. Type jump to start it"),
            Keys("e x i t ret"),
            Log("launcher: konsole ended"),
            // One that the user installed, too.
            Pause(5000),
            Button(true),
            Button(false),
            Pause(4000),
            Keys("j u m p"),
            Pause(6000),
            Keys("ret"),
            Log("launcher: started jump"),
            // KRunner.
            Keys("alt-spc"),
            Pause(4000),
            Keys("d o l p h i n"),
            Pause(6000),
            Keys("ret"),
            Log("launcher: started dolphin"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "lxqt-bus",
        options: WESTON_OPTIONS,
        absolute_mouse: true,
        slow: true,
        bus_test: true,
        services: Some(lxqt::SERVICES),
        steps: &[
            Log("init: launcher is ready"),
            Pixel(900, 790, 0xd8_d8_d8),
            Point(14, 784),
            Button(true),
            Button(false),
            Pixel(470, 284, 0x3c_8c_e6),
            Point(80, 284),
            Button(true),
            Button(false),
            Konsole(133, 139, "> _"),
            // What their needs files say decides who hears whom.
            Keys("b u s minus s p y spc shift-7 ret"),
            Konsole(133, 139, "listening"),
            Keys("b u s minus s e r v e r spc shift-7 ret"),
            Keys("b u s minus c l i e n t ret"),
            Konsole(133, 139, "heard it"),
            Konsole(133, 139, "heard nothing"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "cxx",
        options: HEADLESS_OPTIONS,
        cxx_test: true,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("cxx-test\r"),
            Serial("the end\r\n-global\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "libraries",
        options: HEADLESS_OPTIONS,
        library_test: true,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("library-test\r"),
            Serial("the end\r\n-first\r\n"),
            Log("files: programs share libraries"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "glib-spawn",
        options: HEADLESS_OPTIONS,
        glib_test: true,
        slow: true,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("spawn-test\r"),
            Serial("glib starts programs\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "fish-completions",
        options: ONE_SERIAL,
        slow: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            // Fish loads them while someone types, so nothing in there may print an error.
            Type(concat!(
                "echo start; for c in (command ls /usr/bin) (functions -na) (builtin -n); ",
                "for end in '' -; complete -C \"$c $end\" >/dev/null; end; end; ",
                "echo all (math 1 + 1)\r"
            )),
            Serial("start\r\nall 2\r\n"),
            // Its own errors still show.
            Type("nosuch 1\r"),
            Serial("Unknown command: nosuch"),
            Serial("me\x1b[m@"),
            Type("exit\r"),
        ],
        // Completions start other programs, which don't fit into the memory of a small test.
        as_run: true,
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "sysroot",
        options: HEADLESS_OPTIONS,
        c_example: true,
        steps: &[
            Serial("me\x1b[m@"),
            Type("hello\r"),
            Serial("usage: hello WORD...\r\n"),
            Type("hello kernel os minux\r"),
            Serial("From the shortest to the longest: os minux kernel\r\n"),
            Serial("The square root of 3 is 1.7321.\r\n"),
            Serial(", and home is /var/home/me.\r\n"),
            // It needs nothing from being installed.
            Type("cat /usr/bin/hello > download; ./download one\r"),
            Serial("From the shortest to the longest: one\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "toolchain",
        options: HEADLESS_OPTIONS,
        rust_example: true,
        steps: &[
            Serial("me\x1b[m@"),
            Type("words\r"),
            Serial("usage: words FILE...\r\n"),
            Type("echo one two two > a; echo two three > b; echo no > c\r"),
            Type("words a b nothing\r"),
            Serial("words: nothing: No such file or directory (os error 2)\r\n"),
            Serial("3 two\r\n1 one\r\n1 three\r\n"),
            // Without the name in the arguments, it can't open anything.
            Type("words --also=c a\r"),
            Serial("words: c: "),
            Serial("2 two\r\n1 one\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "blood-run",
        options: BLOOD_OPTIONS,
        steps: &[Log("init: greeter is ready"), Quit],
        ..Test::AS_RUN
    },
    Test {
        name: "console",
        options: ONE_CONSOLE,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Screen("Welcome to fish, the friendly interactive shell\n"),
            Screen("\nme@minux ~> _"),
            // Wrong letters, fixed in the middle and at both ends.
            Keys("x c h o spc h i x home delete e end backspace shift-1"),
            Keys("left left left shift-o shift-h spc ret"),
            Screen("~> echo OH hi!\nOH hi!\nme@minux ~> _"),
            Keys("up ret"),
            Screen("OH hi!\nme@minux ~> echo OH hi!\nOH hi!\nme@minux ~> _"),
            Keys("n o p e ret"),
            Screen("\nfish: Unknown command: nope\n"),
            Keys("c l e a r ret"),
            Screen("me@minux ~> _"),
            // Programs get variables.
            Keys("s e t spc minus x spc shift-a spc apostrophe h i spc y o u apostrophe ret"),
            Keys("p r i n t e n v spc shift-a ret"),
            Screen("~> printenv A\nhi you\nme@minux ~> _"),
            Keys("h a n g ret"),
            Screen("~> hang\nThis program hangs on purpose._"),
            Keys("ctrl-c"),
            Keys("e c h o spc o k ret"),
            Screen("> echo ok\nok\nme@minux ~> _"),
            Keys("e x i t ret"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "fish",
        options: "exit argument=38",
        output: &["init: fish finished: Exited(0)", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("ls -p /; echo it was $status\r"),
            // Folders are blue.
            Serial("etc\x1b[0m/  \x1b[1;34musr\x1b[0m/  \x1b[1;34mvar\x1b[0m/"),
            Serial("it was 0\r\n"),
            Type("printf '%s\\n' b c a > list; sort < list | tr a-z A-Z | nl\r"),
            Serial("1\tA\r\n"),
            Type("for i in (seq 3); echo $i-(uname); end\r"),
            Serial("3-Minux\r\n"),
            Type("echo zone: $TZ\r"),
            Serial("zone: AEST-10AEDT,M10.1.0,M4.1.0/3\r\n"),
            Type("false; or echo no\r"),
            Serial("no\r\n"),
            // The length has a byte above 127 in it.
            Type("yes | head -c 200 | cksum\r"),
            Serial("2557870776 200\r\n"),
            // Ctrl-C ends a program, and not fish. Until the program runs, fish would get
            // it, so this one says something first.
            Type("cat list -\r"),
            Serial("b\r\nc\r\na\r\n"),
            Type("\x03"),
            Serial("\x1b]133;D;130"),
            Type("sleep 60 &\r"),
            Serial("\x1b]133;D;0"),
            Type("pstree\r"),
            Serial("|-fish\r\n| |-sleep\r\n| `-pstree\r\n|-net\r\n|-netcard"),
            Serial("\x1b]133;D;0"),
            Type("jobs; cat </etc/hostname; fg\r"),
            Serial("running\tsleep 60 &"),
            Serial("minux\r\n"),
            Serial("Send job 1 (sleep 60 &) to foreground"),
            // Fish says that before the program has the terminal, and nothing after it.
            Pause(500),
            Type("\x03"),
            Type("echo it ended\r"),
            Serial("it ended\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // What a program could do to the shell through their terminal.
    Test {
        name: "fish-terminal-rights",
        options: "exit argument=38",
        output: &["init: fish finished: Exited(0)", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("cat /usr/bin/cat > cat\r"),
            Serial("\x1b]133;D;0"),
            // It wants everything that someone types, and gets nothing before its turn.
            Type("./cat /dev/tty &\r"),
            Serial("click_events=1\x1b\\\x1b[92mme"),
            Pause(500),
            Type("echo one-(uname)\r"),
            Serial("one-Minux\r\n"),
            Type("echo two-(uname) | cat\r"),
            Serial("two-Minux\r\n"),
            Type("jobs; fg\r"),
            Serial("running\t./cat /dev/tty &"),
            Serial("Send job 1 (./cat /dev/tty &) to foreground"),
            Pause(500),
            Type("its turn\r"),
            Serial("its turn\r\nits turn\r\n"),
            Type("\x03"),
            Pause(500),
            Type("echo three-(uname)\r"),
            Serial("three-Minux\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // The files of someone who used Minux before homes were in `/var/home`.
    Test {
        name: "old-home",
        options: HEADLESS_OPTIONS,
        old_home: true,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("echo $USER $HOME (pwd) (cat note)\r"),
            Serial("me /var/home/me /var/home/me from before\r\n"),
            // Programs in C ask the C library.
            Type("command ls -l note; echo top (command ls /var)\r"),
            Serial(" me me "),
            Serial("top home"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // Our own programs print where the shell says, and problems go somewhere else.
    Test {
        name: "fish-pipes",
        options: ONE_SERIAL,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("echo start; service | command grep files; echo then; pstree | head -n 1\r"),
            Serial("start\r\nfiles            running\r\nthen\r\ninit\r\n"),
            Type("service > list; echo start; command grep -c files list; echo end\r"),
            Serial("start\r\n1\r\nend\r\n"),
            Type("echo start; ping 2>/dev/null; ping 2>&1 | tr a-z A-Z\r"),
            Serial("start\r\nPING: THE FOLLOWING REQUIRED ARGUMENT WAS NOT PROVIDED: <HOST>\r\n"),
            Type("echo start (HOME=/there printenv HOME) end\r"),
            Serial("start /there end\r\n"),
            Type("echo start; service restart nope | cat >/dev/null; sudo ls &| tr w W\r"),
            Serial("start\r\nservice: there is no such service\r\nWho?\r\n"),
            Type("complete -C 'service restart f'\r"),
            Serial("files\trunning\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // Ends programs in the background, but only those that this shell started.
    Test {
        name: "fish-kill",
        options: "exit argument=38",
        output: &["init: fish finished: Exited(0)", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("yes > /dev/null &; for i in 1 2 3; sleep 900 &; end; set last $last_pid\r"),
            Serial("\x1b]133;D;0"),
            Type("echo (count (jobs -p)) jobs\r"),
            Serial("4 jobs\r\n"),
            Type("kill %1; echo it was $status; echo (count (jobs -p)) jobs\r"),
            Serial("it was 0\r\n"),
            Serial("3 jobs\r\n"),
            // Only the command itself gets to end others, and only what it's told to.
            Type("toybox kill $last; echo then $status\r"),
            Serial("No such process\r\n"),
            Serial("then 1\r\n"),
            Type("kill 1234; echo next $status; echo (count (jobs -p)) jobs\r"),
            Serial("kill: bad pid '1234': No such process\r\n"),
            Serial("next 1\r\n"),
            Serial("3 jobs\r\n"),
            // It can't do this, and says so.
            Type("kill -STOP $last; echo stop $status\r"),
            Serial("Invalid argument\r\n"),
            Serial("stop 1\r\n"),
            Type("kill -9 $last; echo nine $status; echo (count (jobs -p)) jobs\r"),
            Serial("nine 0\r\n"),
            Serial("2 jobs\r\n"),
            Type("kill $last; echo again $status\r"),
            Serial("again 1\r\n"),
            // One that never looks at its terminal.
            Type("yes > /dev/null &; fg\r"),
            Serial("to foreground"),
            Pause(500),
            Type("\x03"),
            Serial("\x1b]133;D;0"),
            Type("echo (count (jobs -p)) left\r"),
            Serial("2 left\r\n"),
            // It isn't a job any more, but this shell still started it.
            Type("yes > /dev/null &; disown $last_pid; kill $last_pid; echo disowned $status\r"),
            Serial("disowned 0\r\n"),
            Type("kill (jobs -p); echo all $status; echo (count (jobs -p)) jobs\r"),
            Serial("all 0\r\n"),
            Serial("0 jobs\r\n"),
            Type("pstree\r"),
            Serial("|-fish\r\n| `-pstree\r\n"),
            Type("exit\r"),
        ],
        // Each of the programs takes some megabytes.
        as_run: true,
        slow: true,
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // The real procps, which sees only what this shell started, in a `/proc` of its own.
    Test {
        name: "fish-procps",
        options: "exit argument=38",
        output: &["init: fish finished: Exited(0)", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("yes > /dev/null &; sleep 900 &; sleep 901 &; echo started\r"),
            Serial("started\r\n"),
            Type("ps -e -o comm= | string join ,\r"),
            Serial("fish,yes,sleep,sleep,ps\r\n"),
            Type("ps -o args= -C sleep | string join ,\r"),
            Serial("sleep 900,sleep 901\r\n"),
            Type("test (pgrep yes) = (jobs -p | tail -n 1); echo same $status\r"),
            Serial("same 0\r\n"),
            Type("pgrep -a sleep | string replace -r '^\\d+' N | string join ,\r"),
            Serial("N sleep 900,N sleep 901\r\n"),
            // Services and the rest of the system aren't there.
            Type("pgrep init; echo init $status; pgrep files; echo files $status\r"),
            Serial("init 1\r\n"),
            Serial("files 1\r\n"),
            // To see the shell isn't to be allowed to end it.
            Type("pkill fish; echo shell $status\r"),
            Serial("Operation not permitted"),
            Serial("shell 1\r\n"),
            // Nobody else has a `/proc`.
            Type("cat /proc/1/stat; echo cat $status\r"),
            Serial("cat 1\r\n"),
            Type("pkill -f 'sleep 901'; echo one $status; echo (count (jobs -p)) jobs\r"),
            Serial("one 0\r\n"),
            Serial("2 jobs\r\n"),
            Type("free -m; echo memory $status\r"),
            Serial("Mem:"),
            Serial("memory 0\r\n"),
            Type("uptime -p; echo clock $status\r"),
            Serial("minute"),
            Serial("clock 0\r\n"),
            Type("top -b -n 1 | string match -r 'yes|sleep|Tasks:.*total' | string join ,\r"),
            Serial("total,yes,sleep\r\n"),
            // What sleeps doesn't look busy.
            Type("ps -o stat= -C sleep; ps -o stat= -C yes; echo states $status\r"),
            Serial("S\r\nR\r\nstates 0\r\n"),
            Type("top; echo closed $status\r"),
            // Its head, with the first of the programs below it.
            Serial("\x1b[7m  PID USER"),
            Serial("- yes "),
            Type("q"),
            Serial("closed 0\r\n"),
            Type("pkill yes; pkill sleep; echo all $status; echo (count (jobs -p)) jobs\r"),
            Serial("all 0\r\n"),
            Serial("0 jobs\r\n"),
            Type("pkill sleep; echo none $status\r"),
            Serial("none 1\r\n"),
            Type("exit\r"),
        ],
        as_run: true,
        slow: true,
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // The editor gets the files that it's told about, and no others.
    Test {
        name: "fish-nano",
        options: "exit argument=38",
        output: &["init: fish finished: Exited(0)", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("printf '#!/bin/sh\\nif true\\n' > old.sh; echo secret > private\r"),
            Type("nano old.sh; echo closed $status\r"),
            Serial("GNU nano"),
            // It has colors for this language.
            Serial("\x1b[32mif"),
            Type("\x17true\r"),
            Type("un\x0f"),
            Serial("Write to File: old.sh"),
            Type("\r"),
            Serial("Wrote 2 lines"),
            Type("\x18"),
            // What someone types before that is still for the editor.
            Serial("closed 0\r\n"),
            Type("cat old.sh; echo it was $status\r"),
            Serial("if untrue\r\n"),
            Serial("it was 0\r\n"),
            // One that isn't there yet.
            Type("nano new; echo left $status\r"),
            Serial("New File"),
            Type("fresh\x0f\r"),
            Serial("Wrote 1 line"),
            Type("\ragain\ragain\x0f\r"),
            Serial("Wrote 3 lines"),
            // The others in the same directory aren't there for it, and without a desktop,
            // nobody can pick them.
            Type("\x12private\r"),
            Serial("nano only opens files you start it with"),
            Type("\x18"),
            Serial("left 0\r\n"),
            // It says so before there is anything to lose.
            Type("nano; echo ended $status\r"),
            Serial("start nano with a name: nano FILE"),
            // Control and C is one of its keys, and must not end it.
            Type("lost\x03"),
            Serial("line  1/2"),
            Type("\x0fother\r"),
            Serial("nano only saves files you start it with"),
            Type("\x18n"),
            Serial("ended 0\r\n"),
            Type("cat new; ls\r"),
            Serial("fresh\r\nagain\r\nagain\r\nnew  old.sh  private\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // They can save things, each in a directory of its own.
    Test {
        name: "fish-own-directory",
        options: "exit argument=38",
        output: &["init: fish finished: Exited(0)", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type(
                "cat /usr/bin/cat > game; cp game env; cp game tee; cp game ls; cp game truncate\r",
            ),
            // What saved nothing leaves nothing.
            Type("./env | grep HOME; echo left (command ls .local/programs | wc -l)\r"),
            Serial("=/var/home/me/.local/programs/env-"),
            Serial("left 0\r\n"),
            Type(
                "set own (./env | string replace -f HOME= '' | string replace env- tee-); echo level 3 | ./tee $own/save\r",
            ),
            Serial("level 3\r\n"),
            // It's the same file with another name, so it finds the same directory, but
            // nothing else of the user's.
            Type("mv tee cat; ./cat $own/save; ./ls (pwd)/list\r"),
            Serial("level 3\r\n"),
            Serial("ls: "),
            Type("echo dirs (command ls .local/programs | cut -c 1-4)\r"),
            Serial("dirs tee-\r\n"),
            // Another file with the same name can't see that.
            Type(
                "rm cat; cp env fake; echo >> fake; mv fake cat; ./cat $own/save; echo it was $status\r",
            ),
            Serial("No such file or directory\r\n"),
            Serial("it was 1\r\n"),
            // A quarter of the disk, and the rest is for others.
            Type(
                "./truncate -s 65M $own/big; echo big $status; ./truncate -s 63M $own/big; echo less $status\r",
            ),
            Serial("big 1\r\n"),
            Serial("less 0\r\n"),
            // A script has one, too, and it isn't the one of the program it names.
            Type("printf '#!/usr/bin/printenv HOME\\n' > script; ./script\r"),
            Serial("/var/home/me/.local/programs/script-"),
            // Programs of the system have none.
            Type("printenv HOME\r"),
            Serial("/var/home/me\r\n"),
            Type("rm -r $own; echo gone (command ls .local/programs | wc -l)\r"),
            Serial("gone 0\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // Installs, updates and removes programs, and refuses those of someone else.
    Test {
        name: "fish-hatpak",
        options: "exit argument=38",
        output: &["init: fish finished: Exited(0)", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            // Some repositories are there from the start, and fish knows what is in them.
            Type("complete -C 'hatpak install '; echo; hatpak remote list\r"),
            Serial("skip\tSkips it\r\n"),
            Serial("start\thttps://example.com/start\tFirst programs\t"),
            // The key comes with the system, so nobody else can take their place.
            Type("hatpak find; hatpak remote remove false; hatpak install -y start skip\r"),
            Serial("https://example.com/false: someone else signed its list than before"),
            Serial("skip\t1\tSkips it\tstart\r\n"),
            Serial("Installed skip 1. Type skip to start it\r\n"),
            // It doesn't download the same version again, or it would say so in another line.
            Type("echo lines (count (hatpak install start skip)); hatpak install start skip\r"),
            Serial("lines 1\r\nskip 1 is installed already\r\n"),
            Type("complete -C 'hatpak install -y start s'; hatpak remote remove start\r"),
            Serial("skip\tSkips it\r\n"),
            Serial("skip gets its updates from there."),
            // One that the user removed stays away.
            Type("hatpak remove skip; hatpak remote remove start; hatpak remote | wc -l\r"),
            Serial("Removed start\r\n0\r\n"),
            Type("hatpak install https://example.com/damaged.hatpak; echo a $status\r"),
            Serial("damaged.hatpak: it's damaged, or someone changed it\r\n"),
            Serial("a 1\r\n"),
            // Without a yes, nothing happens.
            Type("hatpak install https://example.com/hop-1.hatpak\r"),
            Serial("hop 1: Hops around\r\nFrom https://example.com/hop-1.hatpak\r\n"),
            Serial("Updates come from https://example.com/programs\r\n"),
            Serial("Install it? [y/N] "),
            Type("\r"),
            Serial("Installed nothing\r\n"),
            // The other way, from a file.
            Type("curl -sO https://example.com/hop-1.hatpak; hatpak show hop-1.hatpak\r"),
            Serial("name\thop\r\ntitle\thop\r\nversion\t1\r\nsummary\tHops around\r\nkey\t"),
            Serial("claims\thttps://example.com/programs\r\nstate\tnew\r\n"),
            Serial("opens\tin a terminal\r\n"),
            Type("hatpak install hop-1.hatpak\r"),
            Serial("From hop-1.hatpak\r\n"),
            Type("y\r"),
            Serial("Installed hop 1. Type hop to start it\r\n"),
            // It reads its own files, but can't change them, and saves things. It sees none of
            // the user's.
            Type(
                "echo private > ~/list; echo 'read x < /app/share/hop/text; echo got $x; echo saved $x >> ~/note; echo b > /app/b; echo b > /etc/fonts/b; echo w $status; read y < /var/home/me/list; echo then (count $y)' | hop\r",
            ),
            Serial("hop gets nothing extra: nothing here can ask you\r\n"),
            Serial("got this is 1\r\n"),
            // Everyone can read the fonts, but nobody gets to change them.
            Serial("w 1\r\n"),
            Serial("then 0\r\n"),
            Type("hatpak install hop-1.hatpak\r"),
            Serial("hop 1 is installed already\r\n"),
            // Someone else can't replace it, also if their version is newer.
            Type("hatpak remote add bad https://example.com/bad/\r"),
            Serial("Added bad: Bad programs from https://example.com/bad, with 1 program\r\n"),
            Type("hatpak install -y https://example.com/bad/hop-3.hatpak; echo c $status\r"),
            Serial("another program called hop is installed"),
            Serial("c 1\r\n"),
            Type("hatpak update\r"),
            Serial("Updated hop from 1 to hop 2\r\n"),
            // The new version finds what the old one saved.
            Type(
                "echo 'read x < /app/share/hop/text; echo got $x; read y < ~/note; echo $y' | hop\r",
            ),
            Serial("got this is 2\r\n"),
            Serial("saved this is 1\r\n"),
            Type("hatpak update; hatpak install hop-1.hatpak\r"),
            Serial("There is nothing new\r\n"),
            Serial("this hop is older than version 2, which is installed\r\n"),
            Type("hatpak list; hatpak find JUMP\r"),
            Serial("hop\t2\thttps://example.com/programs\r\n"),
            Serial("jump\t1\tJumps\tprograms\r\n"),
            // The one that came with a program can get another name.
            Type(
                "hatpak remote add bad https://example.com/programs; hatpak remote add good https://example.com/programs; hatpak remote list\r",
            ),
            Serial("you call https://example.com/bad bad already\r\n"),
            Serial(
                "Added good: Good programs from https://example.com/programs, with 2 programs\r\n",
            ),
            Serial("bad\thttps://example.com/bad\tBad programs\t"),
            Serial("good\thttps://example.com/programs\tGood programs\t"),
            Type("hatpak install -y good jump; hatpak install bad jump; hatpak install new jump\r"),
            Serial("Installed jump 1. Type jump to start it\r\n"),
            Serial("bad has no jump\r\n"),
            Serial("you have no repository called new."),
            Type("hatpak remote remove good\r"),
            Serial("hop gets its updates from there. First: hatpak remove hop\r\n"),
            Type("hatpak install hop\r"),
            Serial("More than one repository has hop:\r\n\r\n   1) bad\r\n   2) good\r\n"),
            Serial("Which one (0 to abort)? [0-2]: "),
            Type("0\r"),
            Serial("[0-2]: 0\r\nInstalled nothing\r\n"),
            Type("hatpak remove --keep-data hop; hop; echo d $status\r"),
            Serial("Removed hop\r\n"),
            Serial("d 127\r\n"),
            // It says that it belongs to a repository whose key is known.
            Type("hatpak install -y https://example.com/bad/hop-3.hatpak; hatpak list; echo e\r"),
            Serial("https://example.com/programs, but someone else signed it\r\n"),
            Serial("e\r\n"),
            Type("hatpak remove jump; hatpak remote remove bad; hatpak remote | wc -l\r"),
            Serial("Removed bad\r\n1\r\n"),
            Type("ls ~/.local/hatpak/{bin,programs,new} | wc -l; exit\r"),
        ],
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        slow: true,
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // What a removed program saved is up to the user.
    Test {
        name: "fish-remove",
        options: "exit argument=38",
        output: &["init: fish finished: Exited(0)", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type(
                "hatpak install -y https://example.com/hop-1.hatpak; echo 'echo saved this is 1 > ~/note; echo done' | hop\r",
            ),
            Serial("Installed hop 1. Type hop to start it\r\n"),
            Serial("\ndone\r\n"),
            // Its settings go to its own home, wherever those of the shell are.
            Type("echo 'echo in $__fish_config_dir' | XDG_CONFIG_HOME=/var/home/me/x hop\r"),
            Serial("in /var/home/me/.local/programs/hop-"),
            // What it saved stays, unless the user wants that gone too.
            Type("hatpak remove hop\r"),
            Serial("Also delete what hop saved for you? [y/N] "),
            Type("\r"),
            Serial("Removed hop\r\nWhat it saved stays in ~/.local/programs/hop-"),
            Type(
                "hop; echo d $status; hatpak install -y https://example.com/hop-1.hatpak; echo 'read x < ~/note; echo now $x' | hop\r",
            ),
            Serial("d 127\r\n"),
            Serial("now saved this is 1\r\n"),
            Type("hatpak remove hop\r"),
            SerialAfter("now saved this is 1\r\n", "saved for you? [y/N] "),
            Type("y\r"),
            Serial("Removed hop\r\nDeleted what hop saved\r\n"),
            Type(
                "echo left (command ls .local/programs | wc -l); hatpak install -y https://example.com/hop-1.hatpak; echo 'read x < ~/note; echo now $x' | hop\r",
            ),
            Serial("left 0\r\n"),
            Serial("\nnow\r\n"),
            Type("hatpak remove --keep-data --delete-data hop; hatpak uninstall --keep-data hop\r"),
            Serial("choose one of --delete-data and --keep-data\r\n"),
            Serial("Removed hop\r\n"),
            Type("exit\r"),
        ],
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        slow: true,
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // Programs that didn't come with the system.
    Test {
        name: "fish-downloads",
        options: "exit argument=38",
        output: &["init: fish finished: Exited(0)", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("echo private > list; cat /usr/bin/cat > cat; cat /usr/bin/ls > ls\r"),
            // It has the name of a program that may read files, and brings its own needs.
            Type("cat /usr/share/needs/cat.needs > cat.needs; ./cat list; echo it was $status\r"),
            Serial("cat: list: No such file or directory\r\n"),
            Serial("it was 1\r\n"),
            // What someone types into it is no secret.
            Type("echo typed | ./cat | tr a-z A-Z\r"),
            Serial("TYPED\r\n"),
            // The mode stays, and stops nothing.
            Type("chmod 000 ls; ls -l ls | cut -c 1-10; ./ls /; echo then $status\r"),
            Serial("----------\r\n"),
            Serial("then 0\r\n"),
            Type("chmod -R u=rwx,g+x,o-r ls; stat -c %a-%A ls\r"),
            Serial("710--rwx--x---\r\n"),
            Type("printf '#!/usr/bin/rm -f\\n' > script; ./script list; cat list\r"),
            Serial("private\r\n"),
            // It wants more, but there is no desktop here that could ask. Then a mistake.
            Type("echo network internet > ls.needs; ./ls -d /\r"),
            Serial("ls gets nothing extra: nothing here can ask you\r\n"),
            Type("echo network everything > ls.needs; ./ls -d /\r"),
            Serial("ls.needs has a mistake in line 1, so it means nothing\r\n"),
            // It can't take more than a quarter of the memory, and the real one can.
            Type("cat /usr/bin/strings > strings\r"),
            Type("echo | ./strings -n 4000000; echo little $status\r"),
            Serial("little 0\r\n"),
            Type("echo | ./strings -n 14000000; echo copy $status\r"),
            Serial("copy 1\r\n"),
            Type("echo | strings -n 14000000; echo real $status\r"),
            Serial("real 0\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "headless",
        options: ONE_SERIAL,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("sudo ls\r"),
            Serial("who?\r\n"),
            Type("su\r"),
            Serial("it's just us here\r\n"),
            Type("snake 124\r"),
            Serial("Score: 0     Best: 0     Arrows or WASD steer"),
            Type("\x1b[A"),
            Serial("Score: 1     Best: 1     Game over"),
            Type("q"),
            Serial("\x1b[?1049l"),
            Serial("\x1b]133;D;0"),
            // This one is C code. Control and U starts the line over, and D ends the
            // input.
            Type("sort -r\r"),
            Serial("\x1b]0;sort -r"),
            Pause(500),
            Type("pear\rappx\x7fle\rjunk\x15fig\r\x04"),
            Serial("fig\r\npear\r\nfig\r\napple\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "snake",
        options: ONE_CONSOLE,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Screen("~> _"),
            // With this number, the first food is right above the snake.
            Keys("s n a k e spc 1 2 4 ret"),
            Screen("Score: 0     Best: 0     Arrows or WASD steer"),
            Pixel(640, 152, 0xff_50_50),
            Keys("up"),
            Screen("Score: 1     Best: 1     Game over"),
            // The head is at the top wall.
            Pixel(640, 40, 0x9c_ff_70),
            Keys("ret"),
            Screen("Score: 0     Best: 1     Arrows or WASD steer"),
            Keys("s p"),
            Screen("Paused"),
            // It turns left and hits a wall. When it turns isn't always the same,
            // so it may eat on the way.
            Keys("a"),
            Screen("Game over"),
            Keys("esc"),
            Screen("~> _"),
            // The memory of the first one must be free again.
            Keys("s n a k e ret"),
            Screen("Arrows or WASD steer"),
            Keys("q"),
            Screen("~> _"),
            Keys("e x i t ret"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "absolute-mouse",
        options: FRAGILE_DESKTOP,
        output: &["init: restarting easton", "init: fish finished: "],
        absolute_mouse: true,
        steps: &[
            Log("init: ps2 is ready"),
            Window(SHELL.0, SHELL.1, "~> _"),
            // The tip of the pointer is exactly there, and moves nowhere by itself.
            Point(640, 700),
            Pixel(640, 700, 0),
            Pixel(639, 700, 0x2b_3a_4a),
            Point(1200, 20),
            Pixel(1200, 20, 0),
            Pixel(1199, 20, 0x2b_3a_4a),
            Pixel(640, 700, 0x2b_3a_4a),
            // Drag the shell by its title bar.
            Point(SHELL.0 as u32 + 100, SHELL.1 as u32 - 12),
            Button(true),
            Point(SHELL.0 as u32 + 200, SHELL.1 as u32 + 38),
            Button(false),
            Point(5, 790),
            Window(SHELL.0 + 100, SHELL.1 + 50, "~> _"),
            // This restarts the driver too, which must find the mouse again.
            Keys("f12"),
            Log("init: restarting easton"),
            Window(SHELL.0, SHELL.1, "Welcome to fish"),
            Keys("e c h o spc o k ret"),
            Window(SHELL.0, SHELL.1, "~> echo ok\nok\nme@minux ~> _"),
            Point(640, 700),
            Pixel(640, 700, 0),
            Pixel(639, 700, 0x2b_3a_4a),
            Keys("e x i t ret"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "desktop",
        options: ONE_DESKTOP,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            // Out of the way, in the bottom right corner.
            Move(1000, 1000),
            Window(SHELL.0, SHELL.1, "~> _"),
            Pixel(20, 20, 0x2b_3a_4a),
            Keys("e c h o spc shift-h i ret"),
            Window(SHELL.0, SHELL.1, "~> echo Hi\nHi\nme@minux ~> _"),
            Keys("s n a k e spc 1 2 4 ret"),
            Window(
                SNAKE.0,
                SNAKE.1,
                "Score: 0     Best: 0     Arrows or WASD steer",
            ),
            // Only the window in front gets keys.
            Keys("up"),
            Window(SNAKE.0, SNAKE.1, "Score: 1     Best: 1     Game over"),
            // A click on the shell brings it to the front.
            Move(-1229, -499),
            Button(true),
            Button(false),
            // It waits, and only runs this afterwards.
            Keys("x ret"),
            Window(SHELL.0, SHELL.1, "~> snake 124\n_"),
            Keys("alt-tab ret"),
            Window(
                SNAKE.0,
                SNAKE.1,
                "Score: 0     Best: 1     Arrows or WASD steer",
            ),
            // Drag it by its title bar, and close it with the button.
            Move(250, -210),
            Button(true),
            Move(400, 200),
            Button(false),
            Window(
                SNAKE.0 + 400,
                SNAKE.1 + 200,
                "Score: 0     Best: 1     Arrows or WASD steer",
            ),
            Move(348, 2),
            Button(true),
            Button(false),
            Pixel(900, 600, 0x2b_3a_4a),
            Window(
                SHELL.0,
                SHELL.1,
                "~> snake 124\nme@minux ~> x\nfish: Unknown command: x\nme@minux ~ [127]> _",
            ),
            Keys("e x i t ret"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "weston",
        slow: true,
        options: "exit argument=18",
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            // The desktop shell picks places at random, but always the same ones.
            Terminal(489, 159, "for instructions on how to use fish\n"),
            // The panel, with the icon of its only button, and the background.
            Pixel(600, 16, 0x29_27_26),
            Pixel(20, 20, 0x55_55_55),
            Pixel(600, 700, 0x8a_84_81),
            // A white part of the pointer.
            Move(-1000, -1000),
            Pixel(1, 2, 0xff_ff_ff),
            Move(1000, 1000),
            Pixel(1, 2, 0x2e_2c_2b),
            // Drags the window by its title. The program asks for that itself, so it's
            // sure to have started once the program shows a later key.
            Move(-1259, -783),
            Move(630, 124),
            Button(true),
            Keys("spc spc"),
            Terminal(489, 159, ">   _"),
            Move(100, 60),
            Terminal(589, 219, ">   _"),
            Button(false),
            Move(1000, 1000),
            Keys("e c h o spc shift-h i ret"),
            Terminal(589, 219, "\nHi\n"),
            Keys("s n a k e spc 1 2 4 ret"),
            Window(438, 226, "Score: 0     Best: 0     Arrows or WASD steer"),
            // Only the window in front gets keys.
            Keys("up"),
            Window(438, 226, "Score: 1     Best: 1     Game over"),
            Keys("q"),
            Terminal(589, 219, "minux  > _"),
            // Copies a word, and pastes it into the same window.
            Move(-685, -573),
            Button(true),
            Move(60, 0),
            Button(false),
            Keys("ctrl-shift-c"),
            Keys("e c h o spc"),
            Keys("ctrl-shift-v"),
            // The text comes a little after the key, and moves the cursor here.
            Pixel(800, 329, 0xeb_eb_eb),
            Keys("ret"),
            Terminal(589, 219, "\nelcome\n"),
            // The button that makes the window as large as the screen.
            Move(616, -25),
            Button(true),
            Button(false),
            Terminal(10, 66, "\nelcome\n"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "labwc",
        options: "exit argument=27",
        system: true,
        disk: true,
        absolute_mouse: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(280, 173, "> _"),
            // By its title, which labwc draws.
            Point(640, 155),
            Button(true),
            Pause(500),
            Point(600, 134),
            Point(540, 105),
            Terminal(180, 123, "> _"),
            Button(false),
            // By its corner. That makes its title longer.
            Point(908, 610),
            Button(true),
            Pause(500),
            Point(1000, 652),
            Point(1050, 672),
            Pixel(950, 105, 0xe1_de_db),
            Button(false),
            Terminal(180, 123, "> _"),
            // Minimizes it, with the first entry of its menu.
            Keys("alt-spc"),
            Pixel(180, 200, 0xfcfbfa),
            Keys("down ret"),
            Pixel(950, 105, 0x00_00_00),
            // And back.
            Keys("alt-tab"),
            Pixel(950, 105, 0xe1_de_db),
            Terminal(180, 123, "> _"),
            // Another one, which gets the keys.
            Keys("meta_l-ret"),
            Terminal(280, 173, "> _"),
            Keys("e x i t ret"),
            Log("init: terminal-2 finished: fish-2 ended"),
            // The first window's title gets darker with the keys.
            Pixel(300, 105, 0xe1_de_db),
            Keys("e x i t ret"),
        ],
        graphics_card: false,
        ..Test::DEFAULT
    },
    Test {
        name: "labwc-rights",
        options: "exit argument=28",
        system: true,
        output: &[
            // In whatever order they end.
            "Exited(0)",
            "Exited(0)",
            "Exited(0)",
            "init: all done",
        ],
        ..Test::DEFAULT
    },
    Test {
        // Only one program can ask in front of everything, and this is another.
        name: "weston-rights",
        options: "exit argument=29",
        system: true,
        output: &["and 1 others can't be used", "init: all done"],
        ..Test::DEFAULT
    },
    Test {
        // Weston follows the window. When its driver restarts, all programs stay.
        name: "weston-screen",
        slow: true,
        options: "exit argument=18",
        system: true,
        disk: true,
        absolute_mouse: true,
        output: &[
            "gpu: using the graphics card",
            "init: restarting gpu: someone asked for it",
            "init: fish finished: ",
            "init: all done",
        ],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Resize(2560, 1600),
            Size(2560, 1600),
            // The panel, the background, and the window where it was.
            Pixel(1200, 16, 0x29_27_26),
            Pixel(1450, 850, 0x8a_84_81),
            Terminal(489, 159, "> _"),
            Resize(1024, 768),
            Size(1024, 768),
            Pixel(600, 16, 0x29_27_26),
            Terminal(489, 159, "> _"),
            // A white part of the pointer, which is in the middle.
            Point(640, 400),
            Pixel(513, 386, 0xff_ff_ff),
            Keys("s e t spc k spc y e s ret"),
            Keys("s e r v i c e spc r e s t a r t spc g p u ret"),
            Log("init: restarting gpu"),
            Keys("e c h o spc shift-4 k ret"),
            Terminal(489, 159, "\nyes\n"),
            Size(1024, 768),
            Pixel(600, 16, 0x29_27_26),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // The same without a graphics card, where the size can't change.
        name: "weston-screen-plain",
        slow: true,
        options: "exit argument=18",
        system: true,
        disk: true,
        graphics_card: false,
        output: &[
            "gpu: using the picture from the bootloader",
            "init: restarting gpu: someone asked for it",
            "init: fish finished: ",
            "init: all done",
        ],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Keys("s e t spc k spc y e s ret"),
            Keys("s e r v i c e spc r e s t a r t spc g p u ret"),
            Log("init: restarting gpu"),
            Keys("e c h o spc shift-4 k ret"),
            Terminal(489, 159, "\nyes\n"),
            Pixel(600, 16, 0x29_27_26),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "labwc-screen",
        options: "exit argument=27",
        system: true,
        disk: true,
        absolute_mouse: true,
        output: &[
            "init: restarting gpu: someone asked for it",
            "init: fish finished: ",
            "init: all done",
        ],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(280, 173, "> _"),
            Resize(1500, 900),
            Size(1500, 900),
            Terminal(280, 173, "> _"),
            Resize(1024, 768),
            Size(1024, 768),
            Keys("s e t spc k spc y e s ret"),
            Keys("s e r v i c e spc r e s t a r t spc g p u ret"),
            Log("init: restarting gpu"),
            Keys("e c h o spc shift-4 k ret"),
            Terminal(280, 173, "\nyes\n"),
            Size(1024, 768),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // The button in the panel opens another terminal.
        name: "weston-button",
        slow: true,
        options: "exit argument=18",
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Move(1000, 1000),
            Terminal(489, 159, "> _"),
            Move(-1259, -783),
            Button(true),
            Button(false),
            Terminal(367, 104, "> _"),
            // Fish's end closes its window, and it stays closed.
            Keys("e x i t ret"),
            Log("init: terminal-2 finished: fish-2 ended"),
            Button(true),
            Button(false),
            Terminal(397, 170, "> _"),
            // So does the button of the window.
            Move(1108, 136),
            Button(true),
            Button(false),
            Log("init: fish-2 finished: it used terminal-2"),
            Keys("e x i t ret"),
        ],
        graphics_card: false,
        ..Test::DEFAULT
    },
    Test {
        // The terminal doesn't type what a program put into the window's title.
        name: "weston-title",
        options: "exit argument=18",
        system: true,
        disk: true,
        absolute_mouse: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            // The title is "typed" and Enter.
            Keys("p r i n t f spc apostrophe backslash e bracket_right 2 semicolon"),
            Keys("t y p e d backslash r backslash a backslash e bracket_left 2 1 t apostrophe"),
            Keys("semicolon spc c a t ret"),
            // Only the answer around it.
            Pause(1000),
            Keys("o k ret"),
            Terminal(489, 159, "]l\\ok\n"),
            Keys("ctrl-d"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // What someone copied goes to another program, even once the first one is gone.
        name: "weston-paste",
        slow: true,
        options: "exit argument=18",
        system: true,
        disk: true,
        absolute_mouse: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Point(20, 16),
            Button(true),
            Button(false),
            Terminal(367, 104, "> _"),
            Keys("e c h o spc m i n u x ret"),
            Terminal(367, 104, "\nminux\n"),
            Point(387, 174),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            // The menu's first entry copies, and the second one pastes.
            RightButton(true),
            RightButton(false),
            // The menu is open.
            Pixel(558, 200, 0xcc_cc_cc),
            Point(417, 180),
            Button(true),
            Button(false),
            Point(1150, 400),
            Button(true),
            Button(false),
            Point(600, 400),
            // This shows what comes in, without the colors that fish has.
            Keys("c a t ret"),
            Terminal(489, 159, "> cat\n_"),
            RightButton(true),
            RightButton(false),
            // The menu is open.
            Pixel(760, 425, 0xcc_cc_cc),
            Point(630, 418),
            Button(true),
            Button(false),
            Terminal(489, 159, "\nminux_"),
            Point(420, 400),
            Button(true),
            Button(false),
            Keys("e x i t ret"),
            Log("init: terminal-2 finished: fish-2 ended"),
            Point(1150, 400),
            Button(true),
            Button(false),
            Keys("ctrl-shift-v"),
            Terminal(489, 159, "\nminuxminux_"),
            Keys("ctrl-c"),
            Terminal(489, 159, "> _"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // Each size takes new memory for the picture, and the text must stay.
        name: "weston-sizes",
        slow: true,
        options: "exit argument=18",
        system: true,
        disk: true,
        absolute_mouse: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Point(481, 131),
            Button(true),
            Point(621, 223),
            Point(902, 54),
            Point(836, 167),
            Point(413, 120),
            Point(475, 230),
            Point(840, 166),
            Point(749, 92),
            Point(615, 46),
            Point(581, 248),
            Point(646, 133),
            Point(758, 121),
            Point(433, 111),
            Point(815, 104),
            Point(495, 40),
            Point(365, 147),
            Point(580, 124),
            Point(530, 188),
            Point(681, 141),
            Point(569, 133),
            Point(561, 236),
            Point(665, 51),
            Point(729, 252),
            Point(529, 114),
            Point(630, 73),
            Point(699, 194),
            Point(363, 213),
            Point(427, 198),
            Point(723, 196),
            Point(852, 201),
            Point(549, 286),
            Point(560, 50),
            // Otherwise, Weston moves the window instead of its corner.
            Terminal(570, 79, "> _"),
            Button(false),
            Keys("spc"),
            Point(1170, 61),
            Button(true),
            Button(false),
            Terminal(10, 66, ">  _"),
            Keys("f11"),
            Keys("spc"),
            Terminal(5, 0, ">   _"),
            Keys("f11"),
            Keys("e c h o spc o k ret"),
            Terminal(10, 66, "\nok\n"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    // An editor draws everything again when its window has another size.
    Test {
        name: "weston-nano",
        slow: true,
        options: "exit argument=18",
        system: true,
        disk: true,
        absolute_mouse: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Keys("n a n o spc n o t e s ret"),
            Terminal(489, 159, " Write Out"),
            Keys("h e y"),
            Terminal(489, 159, "\nhey"),
            // There's more to say in a wide one.
            Keys("f11"),
            Terminal(5, 0, " Undo"),
            Terminal(5, 0, "\nhey"),
            Keys("f11"),
            Terminal(489, 159, "\nhey"),
            Keys("spc y o u ctrl-o ret"),
            Terminal(489, 159, "\nhey you"),
            Keys("ctrl-x"),
            Terminal(489, 159, "> _"),
            Keys("c l e a r semicolon c a t spc n o t e s ret"),
            Terminal(489, 159, "hey you\n"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    // It can save under any name and read any file, but the user picks each of them.
    Test {
        name: "weston-nano-picker",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        system: true,
        disk: true,
        absolute_mouse: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Keys(
                "m k d i r spc d semicolon e c h o spc o t h e r spc shift-dot d slash b semicolon",
            ),
            Keys("e c h o spc o l d spc shift-dot d slash c semicolon n a n o ret"),
            Terminal(489, 159, " Write Out"),
            Keys("h e y ctrl-o n e w dot t x t ret"),
            // That's the picker, with this name, and it takes one key to say yes.
            Pixel(600, 500, 0xff_ff_ff),
            Keys("ret"),
            Pixel(779, 582, 0xeb_eb_eb),
            // It doesn't ask for the same file again. Control and C is one of its keys.
            Keys("spc y o u ctrl-c ret ctrl-o ret"),
            Terminal(489, 159, "\nhey you\n"),
            Pixel(779, 582, 0xeb_eb_eb),
            // Another file to read.
            Keys("ctrl-r d slash b ret"),
            Pixel(600, 400, 0xff_ff_ff),
            Keys("ret"),
            Terminal(489, 159, "\nhey you\nother\n"),
            // Another name, but there is a file with that. Escape leaves it alone.
            Keys("ctrl-o ctrl-k d slash c ret y"),
            Pixel(900, 500, 0xff_ff_ff),
            Keys("ret"),
            Pixel(650, 674, 0xbf_26_19),
            Keys("ret"),
            Pause(500),
            Keys("esc"),
            // "Not saved", in red.
            Pixel(788, 582, 0xe8_73_73),
            Keys("ctrl-o ctrl-k d slash c ret y"),
            Pixel(400, 500, 0xff_ff_ff),
            Keys("ret"),
            Pause(1000),
            Point(740, 686),
            Button(true),
            Button(false),
            Pixel(779, 582, 0xeb_eb_eb),
            Keys("ctrl-x"),
            Terminal(489, 159, "> _"),
            Keys("c l e a r semicolon c a t spc n e w dot t x t spc d slash shift-8 ret"),
            Terminal(489, 159, "hey you\n\nother\nhey you\nother\n"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    // The services come from a file.
    Test {
        name: "own-services",
        exit: 0,
        services: Some(include_str!("../services/small")),
        output: &[
            "init: using the service list of this image",
            "init: adder is ready",
            "init: started demo",
        ],
        second_output: &["hello from the serial driver"],
        steps: &[Log("init: demo finished"), Quit],
        ..Test::DEFAULT
    },
    // One that can't work still leaves a shell.
    Test {
        name: "broken-services",
        exit: 0,
        services: Some(include_str!("../services/broken")),
        output: &[
            "init: the service list has a mistake in line 8: this word doesn't exist",
            "init: starting only fish",
        ],
        steps: &[Screen("~> _"), Quit],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // Fish comes with the kernel, so that works without a disk and `/usr` too.
    Test {
        name: "broken-services-bare",
        exit: 0,
        services: Some(include_str!("../services/broken")),
        output: &["init: starting only fish"],
        steps: &[
            Screen("> _"),
            Keys("e c h o spc shift-h i ret"),
            Screen("\nHi\n"),
            Quit,
        ],
        ..Test::DEFAULT
    },
    // The launcher starts a program as often as someone clicks, and each ends by itself.
    Test {
        name: "weston-launcher",
        slow: true,
        options: WESTON_OPTIONS,
        network: Wire::Fake,
        absolute_mouse: true,
        steps: &[
            Log("init: panel is ready"),
            Pixel(20, 20, 0x55_55_55),
            Point(54, 16),
            Button(true),
            Button(false),
            Log("launcher: started netsurf"),
            Pixel(300, 300, 0xff_ff_ff),
            Point(54, 16),
            Button(true),
            Button(false),
            // Only the second window is that far to the right.
            Pixel(857, 500, 0xff_ff_ff),
            Point(864, 97),
            Button(true),
            Button(false),
            Log("launcher: netsurf ended"),
            // The first one has the keyboard again, and still works.
            Pixel(60, 300, 0xff_ff_ff),
            Point(834, 87),
            Button(true),
            Button(false),
            // The wallpaper, which both windows covered here.
            Pixel(600, 700, 0x8a_84_81),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // Init gets what the bootloader didn't load from `/usr`, and the others don't wait for what
    // is missing there.
    Test {
        name: "programs-from-usr",
        exit: 0,
        services: Some(include_str!("../services/from-usr")),
        output: &[
            "init: files is ready",
            "init: there is no gone in /usr/libexec or /usr/bin",
            "init: gone can't start: Unreadable",
            "init: started printenv",
        ],
        steps: &[Log("init: printenv finished"), Quit],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "missing-program",
        exit: 0,
        services: Some(
            "service names\nprogram names\nframes 64\nkeep answering\n\nservice gone\nprogram gone\nframes 64\nkeep running\n",
        ),
        output: &[
            "init: this image was built without gone",
            "init: starting only fish",
        ],
        steps: &[Screen("~> _"), Quit],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "weston-doom",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        hatpaks: true,
        own_hatpaks: &["doom"],
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            // To the corner. Weston starts the pointer near the other one.
            Move(1300, 1000),
            Terminal(489, 159, "> _"),
            Keys(
                "h a t p a k spc i n s t a l l spc minus y spc h t t p s shift-semicolon slash slash e x a m p l e dot c o m slash d o o m dot h a t p a k ret",
            ),
            Terminal(489, 159, "Installed doom 1.0. Type doom to start it"),
            // The title picture, and the pistol in a new game.
            Keys("d o o m ret"),
            Pixel(778, 498, 0x28_54_1c),
            Keys("esc ret ret ret"),
            Pixel(778, 530, 0x80_01_01),
            // The number of bullets, on the full screen.
            Keys("f11"),
            Pixel(93, 685, 0x5c_01_01),
            // Nothing happens, but Doom finds out where the mouse is.
            Keys("shift shift shift shift"),
            // Half a turn, to the sky behind a window.
            Move(-640, -400),
            Pixel(520, 80, 0x97_97_97),
            Keys("f11"),
            Pixel(504, 644, 0x5c_01_01),
            // The button to maximize, and a double click on the title to go back.
            Move(425, -109),
            Button(true),
            Button(false),
            Pixel(132, 691, 0x5c_01_01),
            Move(-400, -245),
            Button(true),
            Button(false),
            Button(true),
            Button(false),
            Pixel(504, 644, 0x5c_01_01),
            // The bottom right corner, which takes the right edge along.
            Move(433, 656),
            Button(true),
            Move(120, 75),
            // Weston only starts to resize when Doom asks for it, which takes a moment.
            Pixel(1218, 500, 0x3d_6f_9e),
            Button(false),
            Keys("f10"),
            Keys("y"),
            // The next prompt. Doom still gets the keys before that.
            Terminal(489, 159, "minux  > _"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // The mouse stays quick while programs use all CPUs.
        name: "weston-busy",
        slow: true,
        options: "exit argument=18",
        cores: CORES,
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Follow(1000),
            Keys("f o r spc i spc i n spc shift-9 s e q spc 1 2 shift-0 semicolon"),
            Keys("y e s spc shift-dot spc slash d e v slash n u l l spc shift-7 semicolon"),
            Keys("e n d ret"),
            Pause(3000),
            Follow(1000),
            Keys("k i l l spc shift-9 j o b s spc minus p shift-0 ret"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "weston-wheel",
        slow: true,
        options: "exit argument=18",
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Point(900, 300),
            Keys("s e q spc 6 7 ret"),
            Terminal(489, 159, "\n66\n67\n  @minux  > _"),
            // Back to the first line, and down again.
            Wheel(-20),
            Terminal(489, 159, "Welcome to fish"),
            Wheel(20),
            Terminal(489, 159, "\n66\n67\n  @minux  > _"),
            // Every key that types something.
            Keys("e c h o spc apostrophe"),
            Keys("grave_accent 1 2 3 4 5 6 7 8 9 0 minus equal"),
            Keys("q w e r t y u i o p bracket_left bracket_right backslash"),
            Keys("a s d f g h j k l semicolon z x c v b n m comma dot slash apostrophe ret"),
            Terminal(
                489,
                159,
                "\n`1234567890-=qwertyuiop[]\\asdfghjkl;zxcvbnm,./\n",
            ),
            Keys("e c h o spc apostrophe shift-grave_accent shift-1 shift-2 shift-3 shift-4"),
            Keys("shift-5 shift-6 shift-7 shift-8 shift-9 shift-0 shift-minus shift-equal"),
            Keys("shift-q shift-w shift-e shift-r shift-t shift-y shift-u shift-i shift-o"),
            Keys("shift-p shift-bracket_left shift-bracket_right shift-backslash shift-a"),
            Keys("shift-s shift-d shift-f shift-g shift-h shift-j shift-k shift-l"),
            Keys("shift-semicolon shift-apostrophe shift-z shift-x shift-c shift-v shift-b"),
            Keys("shift-n shift-m shift-comma shift-dot shift-slash apostrophe ret"),
            Terminal(
                489,
                159,
                "\n~!@#$%^&*()_+QWERTYUIOP{}|ASDFGHJKL:\"ZXCVBNM<>?\n",
            ),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "weston-netsurf",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Move(1000, 1000),
            Terminal(489, 159, "> _"),
            Keys("n e t s u r f spc e x a m p l e dot c o m slash p a g e ret"),
            // The style and the picture come from another host than the page.
            Pixel(600, 500, 0xff_e0_a0),
            Pixel(130, 300, 0xe0_20_30),
            // The link leads to a third one, with https.
            Pixel(300, 400, 0x30_60_c0),
            Move(-979, -399),
            Button(true),
            Button(false),
            Pixel(600, 500, 0x20_50_30),
            // Back.
            Move(-29, -276),
            Button(true),
            Button(false),
            Pixel(600, 500, 0xff_e0_a0),
            // Another address, with some of it already there.
            Move(309, 0),
            Button(true),
            Button(false),
            Keys("end backspace backspace backspace backspace"),
            Keys("n e x t shift-slash shift-a shift-minus b ret"),
            Pixel(600, 500, 0x20_50_30),
            // A long one, down and up again with the wheel.
            Button(true),
            Button(false),
            Keys(
                "end backspace backspace backspace backspace backspace backspace backspace backspace",
            ),
            Keys("l o n g ret"),
            Pixel(600, 500, 0x20_30_50),
            // The JPEG picture there has two halves.
            Pixel(200, 280, 0x3c_a0_dc),
            Pixel(200, 380, 0xe6_79_1e),
            Move(0, 200),
            Wheel(30),
            Pixel(600, 500, 0xa0_40_80),
            Wheel(-30),
            Pixel(600, 500, 0x20_30_50),
            Move(0, -200),
            // Its lower right corner.
            Move(481, 588),
            Button(true),
            Wiggle(400),
            // Smaller than NetSurf can be, and then larger than before.
            Move(-700, -500),
            Wiggle(80),
            Move(800, 550),
            Pixel(950, 650, 0x20_30_50),
            Button(false),
            // As large as the screen.
            Move(-47, -666),
            // The close button is in its last place, so the window has settled after the
            // resize. Then this one lights up, as white as an empty title bar.
            Pixel(1014, 97, 0xe1_e1_e1),
            Pixel(984, 97, 0xff_ff_ff),
            Button(true),
            Button(false),
            Pixel(1200, 740, 0x20_30_50),
            // And its close button.
            Move(267, -52),
            Button(true),
            Button(false),
            Terminal(489, 159, "minux  > _"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // The browser's button in the panel, and fish's help, which opens it too.
        name: "weston-browser",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Point(54, 16),
            Button(true),
            Button(false),
            // The page that it starts with.
            Pixel(300, 300, 0xff_ff_ff),
            Point(864, 97),
            Button(true),
            Button(false),
            Log("launcher: netsurf ended"),
            // It could make its own directory, though no shell started it.
            Keys("l s spc dot n e t s u r f ret"),
            Terminal(489, 159, "\nCookies  log\n"),
            Keys("h e l p ret"),
            Pixel(600, 500, 0x20_50_30),
            // The prompt is back, and works while the page is still open.
            Point(920, 400),
            Button(true),
            Button(false),
            Keys("e c h o spc shift-h i ret"),
            Terminal(489, 159, "\nHi\n"),
            Point(878, 121),
            Button(true),
            Button(false),
            // The terminal gets the keys a moment after that window is gone.
            Pixel(600, 500, 0),
            Pause(500),
            // Its memory is free again, and fish said nothing about the end.
            // The first keys can get lost while the terminal gets them back.
            Keys("spc spc spc n e t s u r f spc e x a m p l e dot c o m slash l o n g ret"),
            Pixel(600, 500, 0x20_30_50),
            Point(862, 132),
            Button(true),
            Button(false),
            Terminal(489, 159, "minux  > _"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "weston-netsurf-large",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Move(1000, 1000),
            Terminal(489, 159, "> _"),
            Keys("n e t s u r f spc h t t p s shift-semicolon slash slash"),
            Keys("w w w dot e x a m p l e dot c o m slash m a n y ret"),
            // The first and the last of 31 pictures, which come over many connections.
            Pixel(100, 240, 0x3c_a0_dc),
            Pixel(350, 370, 0xe6_79_1e),
            // 12000 elements, which took 25 seconds when NetSurf waited for the clock.
            Move(-600, -675),
            Button(true),
            Button(false),
            Keys("end backspace backspace backspace backspace b u s y ret"),
            Pixel(820, 180, 0x20_30_50),
            Move(364, -28),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            // Two at once. The one behind is still there when the other closes.
            Keys("n e t s u r f spc h t t p s shift-semicolon slash slash"),
            Keys("w w w dot e x a m p l e dot c o m slash m a n y spc shift-7 spc"),
            Keys("n e t s u r f spc h t t p s shift-semicolon slash slash"),
            Keys("w w w dot e x a m p l e dot c o m slash m a n y ret"),
            // Only the second window reaches this far to the left.
            Pixel(90, 270, 0x3c_a0_dc),
            Pixel(90, 405, 0xe6_79_1e),
            Move(-3, 35),
            Button(true),
            Button(false),
            Pixel(356, 395, 0xe6_79_1e),
            Move(20, -7),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "weston-netsurf-local",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            // A file that NetSurf can read, and would show in red.
            Keys("m k d i r spc minus p spc dot n e t s u r f semicolon"),
            Keys("e c h o spc apostrophe shift-comma b o d y spc b g c o l o r equal r e d"),
            Keys("shift-dot apostrophe spc shift-dot spc dot n e t s u r f slash a ret"),
            // A web page puts it into its first frame, and a directory into the second.
            Keys("n e t s u r f spc e x a m p l e dot c o m slash l o c a l ret"),
            Pixel(600, 500, 0x20_30_50),
            Pause(3000),
            Pixel(200, 240, 0xff_ff_ff),
            Pixel(390, 160, 0xff_ff_ff),
            Point(864, 97),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "weston-netsurf-download",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Move(1000, 1000),
            Terminal(489, 159, "> _"),
            Keys("n e t s u r f spc e x a m p l e dot c o m slash f i l e s ret"),
            Pixel(600, 500, 0xff_e0_a0),
            Pixel(300, 240, 0x30_60_c0),
            // The picker's window covers the page.
            Move(-979, -559),
            Button(true),
            Button(false),
            Pixel(700, 300, 0xff_ff_ff),
            Keys("ret"),
            Pixel(700, 300, 0xff_e0_a0),
            // The same file again, now that there is one with this name. Weston puts the
            // window somewhere else.
            Button(true),
            Button(false),
            Pixel(1000, 550, 0xff_ff_ff),
            Keys("ret"),
            Pixel(650, 680, 0xbf_26_19),
            // Only the button replaces it.
            Keys("ret"),
            Move(1017, 438),
            Button(true),
            Button(false),
            Pixel(800, 450, 0xff_e0_a0),
            Move(-274, -582),
            Button(true),
            Button(false),
            Terminal(489, 159, "> _"),
            Keys("c l e a r semicolon l s spc minus shift-a spc shift-d o w n l o a d s ret"),
            Terminal(489, 159, "hello\\ you.zip\n"),
            Keys("c l e a r semicolon c a t spc shift-d o w n l o a d s slash shift-8 ret"),
            Terminal(489, 159, "This is a file\n"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "weston-netsurf-download-odd",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            // From the panel, so init introduces it to the picker instead of fish.
            Point(54, 16),
            Button(true),
            Button(false),
            Pixel(300, 300, 0xff_ff_ff),
            Point(500, 125),
            Button(true),
            Button(false),
            Keys("end"),
            Keys("backspace backspace backspace backspace backspace backspace backspace backspace"),
            Keys("backspace backspace backspace backspace backspace backspace backspace backspace"),
            Keys("backspace backspace backspace backspace backspace backspace backspace backspace"),
            Keys("backspace backspace backspace backspace backspace backspace backspace backspace"),
            Keys("backspace backspace backspace backspace backspace backspace backspace backspace"),
            Keys("e x a m p l e dot c o m slash f i l e s ret"),
            Pixel(600, 500, 0xff_e0_a0),
            Pixel(300, 240, 0x30_60_c0),
            // The name that the server sends for this one leads out of the directory.
            Point(121, 314),
            Button(true),
            Button(false),
            Pixel(700, 300, 0xff_ff_ff),
            Keys("ret"),
            Pixel(700, 300, 0xff_e0_a0),
            // A large one.
            Point(121, 462),
            Button(true),
            Button(false),
            Pixel(1000, 550, 0xff_ff_ff),
            Keys("ret"),
            Pixel(800, 450, 0xff_e0_a0),
            // This one breaks off. That's the N of "Not saved", instead of the S of "Saved".
            Point(121, 388),
            Button(true),
            Button(false),
            Pixel(82, 701, 0x0e_0e_0e),
            Pixel(88, 702, 0x0e_0e_0e),
            Point(864, 97),
            Button(true),
            Button(false),
            Log("launcher: netsurf ended"),
            Keys("c l e a r semicolon c d spc shift-d o w n l o a d s semicolon"),
            Keys("l s spc minus shift-a semicolon w c spc minus c spc shift-8 ret"),
            Terminal(
                489,
                159,
                "evil.zip  large.zip\n     17 evil.zip\n 300000 large.zip\n",
            ),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // A downloaded program asks for a directory when it opens something there. The
        // question covers everything.
        name: "weston-permission",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Keys(
                "m k d i r spc shift-d semicolon spc e c h o spc y e s spc shift-dot spc shift-d slash l semicolon spc c p spc shift-d slash l spc o ret",
            ),
            Keys(
                "c a t spc slash u s r slash b i n slash c a t spc shift-dot spc c a t semicolon spc e c h o spc apostrophe d i r e c t o r y spc shift-grave_accent slash shift-d apostrophe spc shift-dot spc c a t dot n e e d s ret",
            ),
            Keys("c l e a r semicolon spc dot slash c a t spc shift-d slash l spc o ret"),
            // The question, once its buttons work. Escape is no answer.
            Pixel(678, 458, 0x1a_1a_1a),
            Keys("esc"),
            Terminal(
                489,
                159,
                "cat: D/l: Permission denied\ncat: o: No such file",
            ),
            Keys("up ret"),
            Pixel(678, 458, 0x1a_1a_1a),
            Keys("tab ret"),
            // Only what it asked for, and from then on without a question.
            Terminal(489, 159, "yes\ncat: o: No such file or directory\n"),
            Keys(
                "c l e a r semicolon spc dot slash c a t spc shift-d slash l semicolon spc e c h o spc a g a i n ret",
            ),
            Terminal(489, 159, "yes\nagain\n"),
            // Another program with the same name has to ask, and this time it gets nothing.
            Keys(
                "e c h o spc shift-dot shift-dot spc c a t semicolon spc c l e a r semicolon spc dot slash c a t spc shift-d slash l ret",
            ),
            Pixel(678, 458, 0x1a_1a_1a),
            Point(670, 456),
            Button(true),
            Button(false),
            Terminal(489, 159, "cat: D/l: Permission denied\n"),
            Keys("c l e a r semicolon spc dot slash c a t spc shift-d slash l ret"),
            Terminal(
                489,
                159,
                "cat: you said no to this before. To be asked again: permissions forget cat\ncat: ",
            ),
            Keys("c l e a r semicolon spc p e r m i s s i o n s ret"),
            Terminal(489, 159, "cat     no      ~/cat   ~/D\n"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // Who only asked to read a directory can't change it after a yes.
        name: "weston-permission-read",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Keys(
                "m k d i r spc shift-d semicolon spc e c h o spc y e s spc shift-dot spc shift-d slash l semicolon spc c a t spc slash u s r slash b i n slash c a t spc shift-dot spc c a t semicolon spc c a t spc slash u s r slash b i n slash t e e spc shift-dot spc t e e ret",
            ),
            Keys(
                "e c h o spc apostrophe d i r e c t o r y spc shift-grave_accent slash shift-d spc r e a d apostrophe spc shift-backslash spc t e e spc c a t dot n e e d s spc shift-dot spc t e e dot n e e d s ret",
            ),
            Keys("c l e a r semicolon spc dot slash c a t spc shift-d slash l ret"),
            Pixel(678, 458, 0x1a_1a_1a),
            Keys("tab ret"),
            Terminal(489, 159, "yes\n"),
            Keys(
                "c l e a r semicolon spc e c h o spc n o spc shift-backslash spc dot slash t e e spc shift-d slash l ret",
            ),
            // The same file as `cat`, which is Toybox, so the yes counts for it too.
            Terminal(489, 159, "tee: D/l: Permission denied\nno\n"),
            Keys(
                "c l e a r semicolon spc c a t spc shift-d slash l semicolon spc p e r m i s s i o n s ret",
            ),
            Terminal(
                489,
                159,
                "yes\ncat     yes     ~/cat   ~/D (only to read)\n",
            ),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // One yes to the home is one to all directories in there, but not to hidden ones.
        name: "weston-permission-home",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Keys(
                "m k d i r spc a spc b spc dot h semicolon spc e c h o spc o n e spc shift-dot spc a slash f semicolon spc e c h o spc t w o spc shift-dot spc b slash f semicolon spc e c h o spc n o spc shift-dot spc dot h slash f ret",
            ),
            Keys(
                "c a t spc slash u s r slash b i n slash c a t spc shift-dot spc c a t semicolon spc e c h o spc apostrophe d i r e c t o r y spc shift-grave_accent apostrophe spc shift-dot spc c a t dot n e e d s ret",
            ),
            Keys(
                "c l e a r semicolon spc dot slash c a t spc a slash f spc b slash f spc dot h slash f ret",
            ),
            Pixel(678, 469, 0x1a_1a_1a),
            Keys("tab ret"),
            Terminal(489, 159, "one\ntwo\ncat: .h/f: Permission denied"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // A window that opens during the question can't cover it, and gets no keys.
        name: "weston-permission-cover",
        slow: true,
        options: "exit argument=37",
        network: Wire::Fake,
        trusts_fake: true,
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Keys(
                "c a t spc slash u s r slash b i n slash c u r l spc shift-dot spc c u r l semicolon spc e c h o spc n e t w o r k spc i n t e r n e t spc shift-dot spc c u r l dot n e e d s ret",
            ),
            Keys(
                "e c h o spc apostrophe d i r e c t o r y spc shift-grave_accent slash shift-d apostrophe spc shift-dot shift-dot spc c u r l dot n e e d s semicolon spc c l e a r ret",
            ),
            Keys(
                "n e t s u r f spc shift-7 spc dot slash c u r l spc minus s spc e x a m p l e dot c o m slash f i l e s spc shift-dot spc l semicolon spc p e r m i s s i o n s spc shift-dot shift-dot spc l ret",
            ),
            // Long enough for that window.
            Pixel(678, 458, 0x1a_1a_1a),
            Pause(8000),
            Pixel(678, 458, 0x1a_1a_1a),
            Keys("tab ret"),
            // The browser has the keys now.
            Pixel(700, 260, 0xff_ff_ff),
            Point(1150, 500),
            Button(true),
            Button(false),
            Pause(500),
            Keys("c l e a r semicolon spc c a t spc l ret"),
            // It never needed the directory, so nobody asked about that.
            Terminal(489, 159, "curl    yes     ~/curl  the internet\n"),
            // Fish says first that the browser still runs.
            Keys("e x i t ret"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // A program that can't start must not take the others along.
        name: "weston-cramped",
        slow: true,
        options: "exit argument=50",
        absolute_mouse: true,
        system: true,
        disk: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Terminal(489, 159, "> _"),
            Point(54, 16),
            Button(true),
            Button(false),
            Log("init: large can't start: Kernel(OutOfMemory)"),
            Keys("e c h o spc shift-h i ret"),
            Terminal(489, 159, "\nHi\n"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "shaking-window",
        options: ONE_DESKTOP,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Move(1000, 1000),
            Window(SHELL.0, SHELL.1, "~> _"),
            Move(-979, -747),
            Button(true),
            Shake(200),
            Button(false),
            Keys("e x i t ret"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "hanging-window",
        options: ONE_DESKTOP,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Move(1000, 1000),
            Window(SHELL.0, SHELL.1, "~> _"),
            Keys("h a n g ret"),
            Window(SNAKE.0, SNAKE.1, "This program hangs on purpose."),
            Keys("a b c"),
            Move(-1229, -499),
            Button(true),
            Button(false),
            Window(SHELL.0, SHELL.1, "~> hang\n_"),
            Keys("ctrl-c"),
            Window(SHELL.0, SHELL.1, "~ [SIGINT]> _"),
            // Its memory and its place are free again.
            Keys("s n a k e ret"),
            Window(SNAKE.0, SNAKE.1, "Arrows or WASD steer"),
            Keys("q"),
            Window(SHELL.0, SHELL.1, "[SIGINT]> snake\nme@minux ~> _"),
            Keys("e x i t ret"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "closed-shell",
        options: TWO_FISHES,
        output: &[
            "init: other is ready",
            "init: restarting fish: it used terminal",
            "init: restarting terminal: Exited(0)",
            // Either because its terminal is gone, or it notices that first.
            "init: other finished: ",
            "init: all done",
        ],
        steps: &[
            Log("init: ps2 is ready"),
            Move(1000, 1000),
            Window(SHELL.0 + 56, SHELL.1 + 40, "~> _"),
            // Bring the first one to the front, and start something there.
            Move(-1179, -747),
            Button(true),
            Button(false),
            Keys("h a n g ret"),
            Window(SNAKE.0 + 56, SNAKE.1 + 40, "This program hangs on purpose."),
            // Close that shell. Its program must go, too.
            Move(572, 0),
            Button(true),
            Button(false),
            Log("init: restarting fish"),
            // The new one opens where the old one was.
            Window(SHELL.0, SHELL.1, "~> _"),
            Pixel(692, 130, 0),
            Move(28, 40),
            Button(true),
            Button(false),
            Keys("e x i t ret"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "many-windows",
        options: ONE_DESKTOP,
        output: &["init: fish finished: ", "init: all done"],
        steps: &MANY_WINDOWS,
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "crashing-compositor",
        options: FRAGILE_DESKTOP,
        output: &[
            "init: restarting fish: it used terminal",
            "init: restarting terminal: it used easton",
            "init: restarting easton: Exited(101)",
            "init: started easton",
            "init: fish is ready",
            "init: fish finished: ",
            "init: all done",
        ],
        steps: &[
            Log("init: ps2 is ready"),
            Move(1000, 1000),
            Window(SHELL.0, SHELL.1, "~> _"),
            Keys("s n a k e ret"),
            Window(SNAKE.0, SNAKE.1, "Arrows or WASD steer"),
            Keys("f12"),
            Log("init: restarting easton"),
            // The new one comes after that.
            Window(SHELL.0, SHELL.1, "Welcome to fish"),
            Move(1000, 1000),
            Window(SHELL.0, SHELL.1, "~> _"),
            Keys("e c h o spc o k ret"),
            Window(SHELL.0, SHELL.1, "~> echo ok\nok\nme@minux ~> _"),
            Keys("e x i t ret"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "file-service",
        options: "exit argument=13",
        output: &[
            "init: files is ready",
            "init: there is no /var/nothing for demo",
            "demo: read the system",
            "demo: wrote and moved a file",
            "demo: shared a file",
            "demo: came and went",
            "demo: filled it up",
            "init: demo finished: Exited(0)",
        ],
        system: true,
        ..Test::DEFAULT
    },
    Test {
        name: "file-service-damage",
        options: "exit argument=20",
        output: &[
            "files: \"os-release\" in /usr is damaged",
            "demo: the damage didn't get through",
            "init: demo finished: Exited(0)",
        ],
        // The other disk makes no difference.
        disk: true,
        damages_system: true,
        ..Test::DEFAULT
    },
    Test {
        name: "versions-newest",
        options: "exit argument=23",
        steps: &[Log("Minux before"), Keys("ret")],
        output: &["demo: VERSION=after", "init: demo finished: Exited(0)"],
        versions: true,
        ..Test::DEFAULT
    },
    Test {
        name: "versions-rollback",
        options: "exit argument=23",
        steps: &[Log("Minux before"), Keys("down ret")],
        output: &["demo: VERSION=before", "init: demo finished: Exited(0)"],
        versions: true,
        ..Test::DEFAULT
    },
    Test {
        name: "file-service-read-only",
        options: "exit argument=13",
        output: &[
            "init: started reader",
            "demo: only saw the settings",
            "init: reader finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "disk",
        options: "exit argument=16",
        output: &[
            "init: disk is ready",
            "files: the disk has a journal now",
            "files: /var is on the disk",
            "files: changes to /etc go there too",
            "demo: left a note",
            "init: demo finished: Exited(0)",
        ],
        disk: true,
        second_run: &[
            "files: /var is on the disk",
            "demo: the note is still here",
            "init: demo finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "disk-cuts",
        options: "exit argument=44",
        exit: 0,
        output: &["files: /var is on the disk", "demo: found", "demo: saved"],
        steps: &[Log("demo: saved"), Quit],
        disk: true,
        crashes_disk: true,
        cuts: 8,
        ..Test::DEFAULT
    },
    Test {
        name: "home-cuts",
        options: "exit argument=71",
        exit: 0,
        output: &[
            "home: opened the one of eve",
            "home-demo: found",
            "home-demo: saved",
        ],
        steps: &[Log("demo: saved"), Quit],
        slow: true,
        disk: true,
        crashes_disk: true,
        cuts: 8,
        ..Test::DEFAULT
    },
    Test {
        // The power goes out again and again while a home gets encrypted. All files are there in
        // the end, and nothing of them stays on the disk that anyone could read.
        name: "home-moves",
        options: "exit argument=74",
        exit: 0,
        output: &[
            "home-demo: set a password",
            "accounts: encrypting the home of me",
            "accounts: the home of me is encrypted",
            "accounts: removed the old files of me",
            "home: opened the one of me",
            "home-demo: all files are encrypted",
        ],
        steps: &[
            Log("accounts: 10% of the home of me"),
            Reset,
            Log("accounts: 40% of the home of me"),
            Reset,
            Log("accounts: 80% of the home of me"),
            Reset,
            Log("accounts: the home of me is encrypted"),
            Reset,
            Log("home-demo: all files are encrypted"),
            Quit,
        ],
        reboots: true,
        slow: true,
        disk: true,
        crashes_disk: true,
        tpm: true,
        hidden: &["nobody else reads this", "battery staple"],
        ..Test::DEFAULT
    },
    Test {
        // The user hears about it at the login screen, and isn't stuck without a desktop.
        name: "home-cannot-start",
        options: "exit argument=72",
        exit: 0,
        output: &[
            "init: eve is logged in",
            "init: home can't start: Kernel(OutOfMemory)",
            "init: eve logs out",
            "init: restarting accounts: the user has to log in again",
            "home-demo: the home can't open",
        ],
        steps: &[Log("home-demo: the home can't open"), Quit],
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        // Nothing of it can be read on the disk, not even with the password but without the TPM,
        // and no key stays after logging out. The other tests of homes have no TPM.
        name: "home-encrypted",
        options: "exit argument=70",
        exit: 0,
        output: &[
            "init: me is logged in",
            "home-demo: added a user in ",
            "home-demo: the recovery key is ",
            "init: me logs out",
            "accounts: wrong password for eve",
            "home-demo: unlocked in ",
            "init: eve is logged in",
            "home: opened the one of eve",
            "home-demo: wrote a secret",
            "home-demo: encrypted: ",
            "home-demo: plain: ",
            "init: eve logs out",
            "init: the files in the encrypted home are on the disk",
            "init: home finished: nobody is logged in",
        ],
        second_run: &[
            "home: opened the one of eve",
            "home-demo: the secret is still here",
            "init: home finished: nobody is logged in",
        ],
        steps: &[
            Log("home-demo: ready to log out"),
            Secrets("eve", "correct horse", true),
            Log("home-demo: nobody logs in again"),
            Secrets("eve", "correct horse", false),
            Quit,
        ],
        slow: true,
        disk: true,
        tpm: true,
        hidden: &["nobody else reads this", "a-secret-name", "correct horse"],
        ..Test::DEFAULT
    },
    Test {
        name: "disk-driver-crash",
        options: "exit argument=17",
        output: &[
            "demo: crashing the driver",
            "init: restarting demo: it used files",
            "init: restarting files: it used disk",
            "init: restarting disk: Exited(666)",
            "files: finished what was in the disk's journal",
            "files: /var is on the disk",
            "demo: nothing is lost",
            "init: demo finished: Exited(0)",
        ],
        disk: true,
        crashes_disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "disk-missing",
        options: "exit argument=16",
        output: &[
            "files: there is no disk, so /var won't last",
            "demo: there is only memory",
            "init: demo finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "network",
        options: "exit argument=30",
        network: Wire::Fake,
        output: &[
            "net: this is 10.0.2.15",
            "demo: loaded a page",
            "demo: loaded 300000 bytes",
            "demo: got a pong",
            "demo: shared one host",
            "demo: came and went",
            "init: demo finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "sound",
        options: "exit argument=24",
        sound: Sound::Tones([480.0, 960.0]),
        output: &[
            "demo: played a tone",
            "demo: played a tone",
            "demo: played again",
            "init: second finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        // There are no gaps while programs use all CPU time.
        name: "sound-busy",
        options: "exit argument=54",
        sound: Sound::Tones([480.0, 960.0]),
        output: &[
            "demo: played a tone",
            "demo: played a tone",
            "demo: played again",
            "init: second finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "sound-driver-crash",
        options: "exit argument=52",
        sound: Sound::Tones([480.0, 960.0]),
        output: &[
            "init: restarting soundcard: Exited(666)",
            "sound: the card is back",
            // The same programs as before.
            "demo: played a tone",
            "demo: played a tone",
            "demo: played again",
            "init: second finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "sound-not-allowed",
        options: "exit argument=24",
        sound: Sound::Tones([480.0, 960.0]),
        output: &[
            "demo: may not play",
            "init: silent finished: Exited(0)",
            "init: all done",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "sound-missing",
        options: "exit argument=25",
        output: &[
            "sound: there is no sound card",
            "demo: there is no sound",
            "init: demo finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "network-one-host",
        options: "exit argument=30",
        network: Wire::Fake,
        output: &[
            "demo: only reached one host",
            "init: limited finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "network-driver-crash",
        options: "exit argument=31",
        network: Wire::Fake,
        output: &[
            "demo: crashing the driver",
            "init: restarting netcard: Exited(666)",
            "net: the card is back",
            // The same program as before.
            "demo: got the rest of the download",
            "demo: back online",
            "init: demo finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "network-qemu",
        options: "exit argument=32",
        network: Wire::Router,
        output: &[
            "demo: 10.0.2.2 answered 10.0.2.15",
            "init: demo finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "network-missing",
        options: "exit argument=32",
        output: &[
            "net: there is no network card",
            "demo: there is no network",
            "init: demo finished: Exited(0)",
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "ping",
        options: ONE_SERIAL,
        network: Wire::Fake,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("ping -c 2 example.com\r"),
            Serial(
                "Pinging example.com (93.184.216.34) with 56 bytes\r\n64 bytes from 93.184.216.34: seq=1 time",
            ),
            Serial("2 sent, 2 answered\r\n"),
            Type("ping nothing.example.com\r"),
            Serial("ping: nothing.example.com: nothing has that name\r\n"),
            // It gets nothing for these.
            Type("ping internet\r"),
            Serial("ping: internet: that's no host\r\n"),
            Type("ping\r"),
            Serial("Usage: ping [OPTIONS] <HOST>\r\n"),
            Type("ping -c 1 10.0.2.2\r"),
            Serial("64 bytes from 10.0.2.2: seq=1 time"),
            Serial("1 sent, 1 answered\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "wget",
        options: ONE_SERIAL,
        network: Wire::Fake,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            Type("wget -O - http://example.com/\r"),
            Serial("Hello from a tiny internet!\r\n"),
            // To another page there, and to a host that nobody typed.
            Type("wget -O - http://example.com/moved\r"),
            Serial("Hello from a tiny internet!\r\n"),
            Type("wget -O - http://example.com/away\r"),
            Serial("wget: two.example.com:80: This program may not reach that\r\n"),
            Type("wget -O - http://example.com/nothing\r"),
            Serial("wget: response 404\r\n"),
            // Only that command gets the network, but not all the files.
            Type("toybox wget -O - http://example.com/\r"),
            Serial("wget: example.com:80: This program may not reach that\r\n"),
            Type("wget http://example.com/host\r"),
            Serial("\x1b]133;D;0"),
            Type("cat ~/host\r"),
            Serial("example.com"),
            Type("wget -O /var/tmp/host http://example.com/host\r"),
            Serial("wget: /var/tmp/host: Permission denied\r\n"),
            Type("wget -O /var/home/me/two http://example.com/\r"),
            Serial("\x1b]133;D;0"),
            Type("cat two\r"),
            Serial("Hello from a tiny internet!\r\n"),
            Type("cd /usr\r"),
            Type("wget -O x http://example.com/\r"),
            Serial("wget: x: Permission denied\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    Test {
        name: "wget-https",
        options: ONE_SERIAL,
        network: Wire::Fake,
        trusts_fake: true,
        output: &["init: fish finished: ", "init: all done"],
        steps: &[
            Attach,
            Serial("me\x1b[m@"),
            // Its certificate isn't valid in 1970, so this needs the date.
            Type("wget -O - https://example.com/\r"),
            Serial("Hello from a tiny internet!\r\n"),
            // From http to https.
            Type("wget -O - http://example.com/safe\r"),
            Serial("Hello from a tiny internet!\r\n"),
            Type("wget -O - https://old.example.com/host\r"),
            Serial("old.example.com\x1b"),
            Type("wget https://example.com/large\r"),
            Serial("\x1b]133;D;0"),
            Type("wc -c large\r"),
            Serial("300000 large"),
            Type("wget -O - https://liar.example.com/\r"),
            Serial("the certificate of liar.example.com: it's for another name\r\n"),
            Type("wget -O - https://expired.example.com/\r"),
            Serial("expired.example.com: it's too old, or the date here is wrong\r\n"),
            Type("wget -O - https://early.example.com/\r"),
            Serial("early.example.com: it isn't valid yet, or the date here is wrong\r\n"),
            Type("wget -O - https://stranger.example.com/\r"),
            Serial("stranger.example.com: nobody trusted vouches for it\r\n"),
            // The way of google.com: to the other form of its name, and it never says
            // that an answer was all.
            Type("wget -O - https://example.com/www\r"),
            Serial("This is all there is\r\n"),
            Type("wget -O - http://www.example.com/bare\r"),
            Serial("Hello from a tiny internet!\r\n"),
            Type("wget -O - https://example.com/away\r"),
            Serial("wget: two.example.com:80: This program may not reach that\r\n"),
            // The connection breaks.
            Type("wget -O - https://example.com/rude\r"),
            Serial("the connection broke\r\n"),
            // Other commands can't tell whom to trust.
            Type("toybox wget -O - https://example.com/\r"),
            Serial("This program may not reach that\r\n"),
            Type("exit\r"),
        ],
        system: true,
        disk: true,
        ..Test::DEFAULT
    },
    // Programs don't even try to write to a disk that says it's full.
    Test {
        name: "free-space",
        options: HEADLESS_OPTIONS,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("test (stat -f -c %a .) -gt 1000; and echo (math 40 + 2) is room\r"),
            Serial("42 is room\r\n"),
            Type("test (stat -f -c %b /etc) = (stat -f -c %b ~); and echo (math 40 + 3) is it\r"),
            Serial("43 is it\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // If this fails, change `user/init/weston.services` in the same way as init's list.
    Test {
        name: "default-services",
        options: "exit argument=45",
        ..Test::DEFAULT
    },
    Test {
        name: "curl",
        options: HEADLESS_OPTIONS,
        trusts_fake: true,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("curl https://example.com/\r"),
            Serial("Hello from a tiny internet!\r\n"),
            // The server never hangs up, so curl has to know that this was all.
            Type("curl http://example.com/patient\r"),
            Serial("I'll wait\r\n"),
            Type("curl -sO https://example.com/large\r"),
            Type("wc -c large\r"),
            Serial("300000 large"),
            // Not to a host that nobody typed.
            Type("curl -L http://example.com/away\r"),
            Serial("curl: (6) "),
            Type("curl https://liar.example.com/\r"),
            Serial("curl: (60) "),
            // Unlike wget, it notices if something is missing.
            Type("curl https://example.com/rude\r"),
            Serial("curl: (56) "),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "archives",
        options: HEADLESS_OPTIONS,
        trusts_fake: true,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("curl -sO https://example.com/example.zip; unzip example.zip\r"),
            Serial("album/songs/one.txt"),
            Serial("\x1b]133;D;0"),
            Type("echo is (cat album/songs/one.txt) (wc -l album/numbers.txt)\r"),
            Serial("is la la la 2000 album/numbers.txt\r\n"),
            Type("unzip -l example.zip\r"),
            Serial("8893"),
            Serial("album/numbers.txt"),
            // Only one file, to another directory.
            Type(
                "mkdir d; unzip -q example.zip album/numbers.txt -d d; echo in (find d -type f)\r",
            ),
            Serial("in d/album/numbers.txt\r\n"),
            Type("cmp d/album/numbers.txt album/numbers.txt; echo same $status\r"),
            Serial("same 0\r\n"),
            // Tar, with what it makes itself, and with a directory elsewhere.
            Type("tar czf a.tar.gz album; rm -r album; tar tf a.tar.gz\r"),
            Serial("album/songs/one.txt\r\n"),
            Type(
                "tar xf a.tar.gz; tar -xzf a.tar.gz -C d album/songs; echo is (cat d/album/songs/one.txt) (wc -l album/numbers.txt)\r",
            ),
            Serial("is la la la 2000 album/numbers.txt\r\n"),
            // One from Linux whose directory of words takes 64 MB to read, as with `xz -9`,
            // and one made here.
            Type(
                "rm -r album; curl -sO https://example.com/example.tar.xz; tar xf example.tar.xz; echo is (cat album/songs/one.txt)\r",
            ),
            Serial("is la la la\r\n"),
            Type(
                "tar cJf b.tar.xz album; rm -r album; tar xf b.tar.xz; echo is (wc -l album/numbers.txt)\r",
            ),
            Serial("is 2000 album/numbers.txt\r\n"),
            // It reads zip files, too.
            Type("rm -r album; tar xf example.zip; echo is (cat album/songs/one.txt)\r"),
            Serial("is la la la\r\n"),
            // Nothing lands outside.
            Type("mkdir e; curl -sO https://example.com/evil.zip; unzip evil.zip -d e\r"),
            Serial("\x1b]133;D;"),
            Type("echo found (find . -name outside -o -name absolute -o -name good)\r"),
            Serial("found ./e/good\r\n"),
            // Not even if tar is told not to care.
            Type("rm e/good; tar xPf evil.zip -C e\r"),
            Serial("\x1b]133;D;1"),
            Type("echo found (find . -name outside -o -name absolute -o -name good)\r"),
            Serial("found ./e/good\r\n"),
            // To look into an archive takes no more than that. It can't be changed.
            Type("unzip nothing.zip\r"),
            Serial("nothing.zip"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "tree",
        options: HEADLESS_OPTIONS,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("mkdir -p a/b/c d; touch a/one a/b/two d/three a/.hidden; tree a\r"),
            Serial("a\r\n"),
            Serial("├── b\r\n"),
            Serial("│\u{a0}\u{a0} ├── c\r\n"),
            Serial("│\u{a0}\u{a0} └── two\r\n"),
            Serial("└── one\r\n"),
            Serial("3 directories, 2 files\r\n"),
            // The current directory, with everything in it.
            Type("cd a; tree -a\r"),
            Serial("├── .hidden\r\n"),
            Serial("3 directories, 3 files\r\n"),
            Type("tree -L 1 --noreport | tail -n 1\r"),
            Serial("└── one\r\n"),
            // A file for the output is the only one that it changes.
            Type("tree -o ../list ../d; cat ../list\r"),
            Serial("└── three\r\n"),
            Type("tree nothing\r"),
            Serial("nothing  [error opening dir]\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        name: "fastfetch",
        options: HEADLESS_OPTIONS,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            // All that it knows, one line each, beside the logo from `image/`.
            Type("fastfetch\r"),
            Serial("MMMMMMMM"),
            Serial("OS\x1b[m: \x1b[mMinux x86_64"),
            Serial("Kernel\x1b[m: \x1b[mMinux 0.1.0"),
            Serial("Uptime\x1b[m: "),
            Serial("Shell\x1b[m: \x1b[mfish"),
            Serial("CPU\x1b[m: "),
            Serial("Memory\x1b[m: "),
            Serial("Disk (/var/home/me)\x1b[m: "),
            Serial(" - ext3"),
            Serial("\x1b]133;D;0"),
            // Without a terminal, it's plain text, and what it can't know isn't there.
            Type(
                "fastfetch --logo none | string match -r '^(?:GPU|Local IP|Swap|Host).*'; echo none $status\r",
            ),
            Serial("none 1\r\n"),
            // Your own settings.
            Type(
                "echo '{\"logo\": null, \"modules\": [\"os\"]}' > ~/.config/fastfetch/config.jsonc\r",
            ),
            Serial("\x1b]133;D;0"),
            Type("fastfetch | cat; echo own $status\r"),
            Serial("OS: Minux x86_64\r\nown 0\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    // What `user/commands/` makes: help, errors and completions.
    Test {
        name: "commands",
        options: HEADLESS_OPTIONS,
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("service --help\r"),
            Serial("Usage: service [OPTIONS] [COMMAND]\r\n"),
            Serial("  restart  End a service and start it again\r\n"),
            Serial("  stop     End a service, and all that need it, until you start it again\r\n"),
            Serial("\x1b]133;D;0"),
            Type("poweroff --now\r"),
            Serial("poweroff: unexpected argument '--now' found\r\n"),
            Serial("\x1b]133;D;2"),
            Type("ping -c 0 example.com 2>/dev/null; echo code $status\r"),
            Serial("code 2\r\n"),
            Type("snake fast\r"),
            Serial("snake: invalid value 'fast' for '<SEED>'\r\n"),
            Type("echo is (A=1 B=2 printenv B A)\r"),
            Serial("is 2 1\r\n"),
            Type("permissions forget cat\r"),
            Serial("permissions: nothing here asks for permissions\r\n"),
            Type("user remove bob --manages\r"),
            Serial("user: unexpected argument '--manages' found\r\n"),
            Serial("\x1b]133;D;2"),
            Type("logout now\r"),
            Serial("logout: unexpected argument 'now' found\r\n"),
            Serial("\x1b]133;D;2"),
            Type("complete -C 'user '; complete -C 'user add --m'\r"),
            Serial("password\tChange your own password\r\n"),
            Serial("--manages\tThey may add and remove users, too\r\n"),
            Type("complete -C 'service '; complete -C 'service restart netc'\r"),
            Serial("restart\tEnd a service and start it again\r\n"),
            Serial("netcard\trunning\r\n"),
            Type("complete -C 'service stop netc'\r"),
            Serial("netcard\trunning\r\n"),
            Type("complete -C 'ping -'; complete -C 'printenv HOM'; complete -C 'reboot '\r"),
            Serial("-c\tHow often to ask\r\n"),
            Serial("HOME\r\n"),
            Quit,
        ],
        ..Test::AS_RUN
    },
    Test {
        // A program draws on this computer's GPU, even after the driver restarted. One
        // that nobody handed it can't.
        name: "fish-gpu",
        options: "exit argument=53",
        gpu: Gpu::Shared,
        slow: true,
        system: true,
        disk: true,
        output: &[
            "gpu: using the graphics card, also for 3D",
            "init: restarting gpu: someone asked for it",
            "gpu: using the graphics card, also for 3D",
            "init: all done",
        ],
        steps: &[
            Attach,
            Serial("~\x1b[m\x1b[m> "),
            Type("gpu-test\r"),
            Serial("3D by "),
            Serial("The card drew a cube\r\n"),
            Serial("And its back\r\n"),
            Serial("Nobody else can reach it\r\n"),
            Serial("Downloads get clean memory, and not all\r\n"),
            Serial("\x1b]133;D;0"),
            Type("service restart gpu\r"),
            Log("init: restarting gpu"),
            Type("gpu-test; gpu-test\r"),
            Serial("Nobody else can reach it\r\n"),
            Serial("Nobody else can reach it\r\n"),
            Serial("\x1b]133;D;0"),
            Type("cp /usr/bin/gpu-test copy; chmod +x copy; ./copy\r"),
            Serial("gpu-test: this program may not use the graphics card\r\n"),
            Type("exit\r"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // The driver restarts while the card draws the desktop and a window. The card forgot
        // all of it, so the desktop starts again, and the card draws that one too.
        name: "weston-gpu",
        options: "exit argument=18",
        gpu: Gpu::Shared,
        slow: true,
        system: true,
        disk: true,
        output: &[
            "gpu: using the graphics card, also for 3D",
            "gpu: the screen shows pictures of the card",
            "init: restarting gpu: someone asked for it",
            "gpu: using the graphics card, also for 3D",
            "init: restarting compositor: Exited(1)",
            "gpu: the screen shows pictures of the card",
            "init: fish finished: Exited(7)",
            "init: all done",
        ],
        steps: &[
            Log("gpu: the screen shows pictures of the card"),
            Pause(6000),
            // All in one line, because the window takes the keyboard.
            Keys("g p u minus t e s t spc shift-7 spc s l e e p spc 5 semicolon spc"),
            Keys("s e r v i c e spc r e s t a r t spc g p u ret"),
            Log("init: restarting compositor"),
            Pause(15_000),
            Keys("e x i t spc 7 ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // OpenGL through Mesa, in a window. The program counts its pictures.
        name: "weston-egl",
        options: "exit argument=18",
        gpu: Gpu::Shared,
        slow: true,
        system: true,
        disk: true,
        output: &[
            "gpu: using the graphics card, also for 3D",
            // The compositor draws with it as well.
            "gpu: the screen shows pictures of the card",
            "init: fish finished: Exited(0)",
            "init: all done",
        ],
        steps: &[
            Log("init: ps2 is ready"),
            Pause(6000),
            // The window takes the keyboard, and closes with Escape. Each line that it writes
            // is about five seconds.
            Keys("w e s t o n minus s i m p l e minus e g l spc shift-dot spc l o g semicolon spc"),
            Keys("g r e p spc f p s spc l o g semicolon spc e x i t spc shift-4 s t a t u s ret"),
            Pause(25_000),
            Keys("esc"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // A downloaded program asks the user for the card, and draws with it after a yes.
        // Once the user forgot that and says no, there is no 3D for it.
        name: "weston-permission-gpu",
        options: "exit argument=37",
        gpu: Gpu::Shared,
        absolute_mouse: true,
        slow: true,
        system: true,
        disk: true,
        output: &["init: fish finished: Exited(4)", "init: all done"],
        steps: &[
            Log("init: ps2 is ready"),
            Pause(6000),
            Keys(
                "c p spc slash u s r slash b i n slash w e s t o n minus s i m p l e minus e g l spc e g l ret",
            ),
            Keys(
                "e c h o spc w i n d o w spc shift-dot spc e g l dot n e e d s semicolon spc e c h o spc g p u spc shift-dot shift-dot spc e g l dot n e e d s ret",
            ),
            Keys(
                "dot slash e g l spc shift-dot spc l o g semicolon spc g r e p spc f p s spc l o g",
            ),
            Keys("semicolon spc a n d spc p e r m i s s i o n s spc f o r g e t spc e g l ret"),
            Pause(8000),
            Keys("tab ret"),
            Pause(15_000),
            Keys("esc"),
            Pause(2000),
            // If it could draw now, it wouldn't end.
            Keys("dot slash e g l semicolon spc o r spc e x i t spc 4 ret"),
            Pause(8000),
            Keys("ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "labwc-egl",
        options: "exit argument=27",
        gpu: Gpu::Shared,
        slow: true,
        system: true,
        disk: true,
        output: &[
            "gpu: using the graphics card, also for 3D",
            // The compositor draws with it as well.
            "gpu: the screen shows pictures of the card",
            "init: fish finished: Exited(0)",
            "init: all done",
        ],
        steps: &[
            Log("init: ps2 is ready"),
            Pause(8000),
            // The window takes the keyboard, and closes with Escape. Each line that it writes
            // is about five seconds.
            Keys("w e s t o n minus s i m p l e minus e g l spc shift-dot spc l o g semicolon spc"),
            Keys("g r e p spc f p s spc l o g semicolon spc e x i t spc shift-4 s t a t u s ret"),
            Pause(25_000),
            Keys("esc"),
        ],
        ..Test::DEFAULT
    },
    Test {
        // The card is there, but can't draw.
        name: "fish-gpu-flat",
        options: "exit argument=53",
        gpu: Gpu::Flat,
        system: true,
        output: &["gpu: using the graphics card\r\n", "init: all done"],
        steps: NO_3D,
        ..Test::DEFAULT
    },
    Test {
        name: "fish-gpu-none",
        options: "exit argument=53",
        system: true,
        output: &[
            "gpu: using the picture from the bootloader",
            "init: all done",
        ],
        steps: NO_3D,
        ..Test::DEFAULT
    },
    Test {
        name: "circular-services",
        options: "exit argument=3",
        exit: FAILURE,
        output: &["init: not starting anything: chicken: services wait for each other in a circle"],
        ..Test::DEFAULT
    },
];

fn main() -> ExitCode {
    let Cli { task, cores } = Cli::parse();
    let result = match task {
        Task::Build => {
            normal_image("minux", WESTON_OPTIONS).map(|(disk, _)| println!("{}", disk.display()))
        }
        Task::Run {
            what,
            gpu,
            no_build,
            installed,
            with,
            memory,
        } => {
            if no_build {
                prebuilt::use_last();
            }
            let hardware = (cores, gpu, memory);
            match what {
                what if installed => run_installed(&what, hardware),
                What::Mode(mode @ (Mode::Lxqt | Mode::Gtk | Mode::Kde)) => {
                    run_desktop(&mode, &with, hardware)
                }
                _ if !with.is_empty() => Err("--with only works for kde, lxqt and gtk".into()),
                What::Mode(Mode::Qt) => run_qt(hardware),
                What::Mode(mode) => run(&mode, hardware),
                What::Image(file) => run_distro(&file, hardware),
            }
        }
        Task::Base => base(),
        Task::Pack {
            desktop: Desktop::Kde,
            file,
        } => pack_desktop(&Mode::Kde, &file).map(|()| println!("{}", file.display())),
        Task::Check { file } => check_image(&file).map(|()| println!("It boots.")),
        Task::Image { file } => {
            distro_image(&file, "").map(|(disk, _, _)| println!("{}", disk.display()))
        }
        Task::Key { file } => keys::create(&file).map(|public| {
            println!(
                "{} is the private key. Keep it safe, and never share it.",
                file.display()
            );
            println!("{} goes into the image.", public.display());
        }),
        Task::Sign { file, key, to } => match to {
            Some(to) => sign_image(&file, &key, &to).map(|()| to),
            None => sign_distro(&file, &key),
        }
        .map(|path| println!("{}", path.display())),
        Task::Hatpak { directory, key } => {
            hatpak::pack(&directory, &key).map(|path| println!("{}", path.display()))
        }
        Task::Repository {
            directory,
            key,
            title,
            elsewhere,
        } => hatpak::repository(
            &directory,
            &key,
            &title,
            hatpak::elsewhere(&elsewhere).as_ref(),
        )
        .map(|path| println!("{}", path.display())),
        Task::Publish {
            directory,
            key,
            elsewhere,
            prepared,
        } => hatpak::publish(
            &directory,
            &key,
            hatpak::elsewhere(&elsewhere).as_ref(),
            prepared.as_deref(),
        )
        .map(|path| println!("{}", path.display())),
        Task::Prepare {
            directory,
            prepared,
        } => hatpak::prepare(&directory, &prepared),
        Task::Gtk => gtk::build(),
        Task::Prebuilt { what } => match what {
            Prebuilt::Name { group } => prebuilt::group(&group)
                .and_then(prebuilt::current_name)
                .map(|name| println!("{name}")),
            Prebuilt::Pack { group, directory } => prebuilt::group(&group)
                .and_then(|group| prebuilt::pack(group, &directory))
                .map(|path| println!("{}", path.display())),
            Prebuilt::Describe { group, directory } => prebuilt::group(&group)
                .and_then(|group| prebuilt::describe(group, &directory))
                .map(|path| println!("{}", path.display())),
            Prebuilt::Sign { file, key } => {
                prebuilt::sign(&file, &key).map(|path| println!("{}", path.display()))
            }
        },
        Task::Recipes {
            names,
            list,
            recipes,
            to,
        } => recipes::run(&names, list.as_deref(), recipes.as_deref(), to.as_deref()),
        Task::Sysroot { libraries } => sysroot::make().and_then(|path| {
            if libraries {
                libraries::add(&path)?;
                libraries::hide_opengl(&path)?;
            }
            println!("{}", path.display());
            Ok(())
        }),
        Task::Toolchain => sysroot::archive()
            .and_then(|()| toolchain::make())
            .map(|path| println!("{}", path.display())),
        Task::Test { name } => test(&name, cores),
        Task::Speed => speed(),
        Task::Verify => verify(),
        Task::Completions => cli::completions(&mut std::io::stdout()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// How many CPUs Minux gets, if someone chose that, whether it can draw on this
/// computer's GPU, and its memory in GB.
type Hardware = (Option<usize>, bool, u32);

/// How many CPUs people get: some, but never more than the computer has.
fn usual_cores() -> usize {
    thread::available_parallelism().map_or(1, |n| n.get().min(CORES))
}

/// The seconds since 1970, which number versions.
fn now_number() -> Result<u64> {
    Ok(SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs())
}

/// An image for people. Blood takes a large download, so it's only in there if they ask.
fn normal_image(name: &str, options: &str) -> Result<(PathBuf, usize)> {
    // The others don't have windows.
    let own = own_programs(options);
    build_guest(options == BLOOD_OPTIONS, own)?;
    let title = format!("Minux from {}", now()?);
    let system = system(own, usr()?, None)?;
    install(name, new_version(options, system, &title)?.from_here(), "")
}

/// The date and time in the person's own time zone, which only this command knows.
fn now() -> Result<String> {
    date("+%Y-%m-%d %H:%M:%S")
}

fn date(format: &str) -> Result<String> {
    let date = Command::new("date").arg(format).output()?;
    Ok(str::from_utf8(&date.stdout)?.trim().to_owned())
}

/// The name of the image that distros start from.
const BASE: &str = "localhost/minux-base:latest";

/// Makes the image that distros start from.
fn base() -> Result<()> {
    let path = root().join("target/minux-base.tar");
    build_guest(false, DISTRO)?;
    oci::write(&path, BASE, &[oci::layer(&base_tree()?)?])?;
    println!("{}", path.display());
    Ok(())
}

/// The files of the base image.
fn base_tree() -> Result<oci::Tree> {
    Ok(system(DISTRO, usr()?, None)?.into_tree(distro::DEFAULT_SERVICES))
}

/// Makes a disk from an image that someone made for a distro. Returns its path, how many
/// versions are on it, and the options for the kernel.
fn distro_image(file: &Path, more_settings: &str) -> Result<(PathBuf, usize, &'static str)> {
    install_distro(
        file,
        &format!("distro-{}", distro_name(file)?),
        more_settings,
    )
}

/// The same for a disk with another name.
fn install_distro(
    file: &Path,
    name: &str,
    more_settings: &str,
) -> Result<(PathBuf, usize, &'static str)> {
    let distro = read_distro(file)?;
    let options = system_image::distro::mode_options(&distro.mode)?;
    let signature = signature_path(file);
    let signature = match signature.exists() {
        true => Some(fs::read_to_string(signature)?),
        // Those from a registry have it inside.
        false => distro.signature.clone(),
    };
    // The disk only takes it if this is right.
    let title = match &signature {
        Some(text) => {
            let statement = Statement::read(text).ok_or("the signature makes no sense")?;
            statement.title.to_owned()
        }
        None => format!("{} from {}", distro.name(), now()?),
    };
    let mut new = new_version(options, distro, &title)?;
    if let Some(signature) = signature {
        new = new.with_signature(signature);
    }
    let (disk, versions) = install(name, new, more_settings)?;
    Ok((disk, versions, options))
}

fn read_distro(file: &Path) -> Result<Distro> {
    let tree = oci::read(file).map_err(|error| format!("{}: {error}", file.display()))?;
    distro::from_tree(&tree)
}

fn signature_path(file: &Path) -> PathBuf {
    file.with_added_extension("sig")
}

/// Writes the signature for an image to a file beside it. Returns its path.
fn sign_distro(file: &Path, key: &Path) -> Result<PathBuf> {
    let private = keys::read_private(key)?;
    let distro = read_distro(file)?;
    if distro.key.is_none() {
        return Err("the image has no /usr/lib/minux/key with the public key".into());
    }
    if distro.key != Some(signed::public_key(&private)) {
        println!("The image has another public key. After this version, only that one counts.");
    }
    let path = signature_path(file);
    fs::write(&path, sign_version(distro, &private)?)?;
    Ok(path)
}

/// The signature for a version, which gets a title with the time from now.
fn sign_version(distro: Distro, private: &[u8; 32]) -> Result<String> {
    // Others may be in another time zone.
    let title = format!("{} from {} {}", distro.name(), now()?, date("+%Z")?);
    let options = system_image::distro::mode_options(&distro.mode)?;
    // Later ones have higher numbers.
    let number = now_number()?;
    let statement = Statement {
        title: &title,
        number,
        hash: new_version(options, distro, &title)?.hash,
    };
    let text = statement
        .sign(private)
        .ok_or("the name has several lines")?;
    Ok(text)
}

/// Writes a signed image that a registry can have: the signature is inside, and so is the
/// public key, in place of any that was there.
fn sign_image(file: &Path, key: &Path, to: &Path) -> Result<()> {
    let private = keys::read_private(key)?;
    let mut tree = oci::read(file).map_err(|error| format!("{}: {error}", file.display()))?;
    let public = format!("{}\n", signed::to_hex(&signed::public_key(&private)));
    let node = |text: String| oci::Node::File(text.into());
    tree.insert("usr/lib/minux/key".to_owned(), node(public));
    let signature = "usr/lib/minux/signature";
    tree.remove(signature);
    let text = sign_version(distro::from_tree(&tree)?, &private)?;
    let last = [(signature.to_owned(), node(text))].into();
    let layers = [oci::layer(&tree)?, oci::layer(&last)?];
    oci::write(to, "localhost/signed:latest", &layers)
}

fn distro_name(file: &Path) -> Result<&str> {
    let name = file.file_stem().and_then(|name| name.to_str());
    Ok(name.ok_or("the file needs a name")?)
}

/// Whether QEMU can run Minux directly on this computer's CPU. Tests never do, so
/// that they are the same everywhere.
fn can_use_kvm() -> bool {
    let mut options = fs::OpenOptions::new();
    cfg!(target_arch = "x86_64") && options.read(true).write(true).open("/dev/kvm").is_ok()
}

fn can_open_windows() -> bool {
    let set = |name| env::var_os(name).is_some_and(|value| !value.is_empty());
    cfg!(not(target_os = "linux")) || set("DISPLAY") || set("WAYLAND_DISPLAY")
}

fn run(mode: &Mode, hardware: Hardware) -> Result<()> {
    let (name, options) = disk_name(mode);
    let (system, versions) = normal_image(name, options)?;
    start(
        &system,
        versions,
        options,
        &root().join("disk.qcow2"),
        hardware,
    )
}

/// The desktop with one more program: the one that tests Qt.
fn run_qt(hardware: Hardware) -> Result<()> {
    let (name, options) = disk_name(&Mode::Qt);
    let own = own_programs(options);
    build_guest(false, own)?;
    let mut usr = usr()?;
    let needs = "user/qt/test/qt-test.needs";
    add_program(&mut usr, "qt-test", qt::test_program()?, needs)?;
    let title = format!("Minux with Qt from {}", now()?);
    let system = system(own, usr, None)?;
    let offer = new_version(options, system, &title)?.from_here();
    let (system, versions) = install(name, offer, "")?;
    println!("Click the terminal in the panel and type qt-test to open a window from Qt.");
    start(
        &system,
        versions,
        options,
        &root().join("disk.qcow2"),
        hardware,
    )
}

/// LXQt or KDE in place of Weston, or LXQt with the programs that use GTK 4.
fn run_desktop(mode: &Mode, with: &[PathBuf], hardware: Hardware) -> Result<()> {
    let system = desktop(mode, with)?;
    let title = format!("{} from {}", system.name(), now()?);
    let offer = new_version(WESTON_OPTIONS, system, &title)?.from_here();
    let (image, options) = disk_name(mode);
    let (system, versions) = install(image, offer, "")?;
    start(
        &system,
        versions,
        options,
        &root().join("disk.qcow2"),
        hardware,
    )
}

/// What `run` calls the disk with the versions, and the options for the kernel.
fn disk_name(mode: &Mode) -> (&'static str, &'static str) {
    match mode {
        Mode::Weston => ("minux", WESTON_OPTIONS),
        Mode::Labwc => ("minux-labwc", LABWC_OPTIONS),
        Mode::Easton => ("minux-easton", EASTON_OPTIONS),
        Mode::Console => ("minux-console", CONSOLE_OPTIONS),
        Mode::Headless => ("minux-headless", HEADLESS_OPTIONS),
        Mode::Blood => ("minux-blood", BLOOD_OPTIONS),
        Mode::Qt => ("minux-qt", WESTON_OPTIONS),
        Mode::Lxqt => ("minux-lxqt", WESTON_OPTIONS),
        Mode::Gtk => ("minux-gtk", WESTON_OPTIONS),
        Mode::Kde => ("minux-kde", WESTON_OPTIONS),
    }
}

/// Starts what a disk has, without building anything.
fn run_installed(what: &What, hardware: Hardware) -> Result<()> {
    let What::Mode(mode) = what else {
        return Err("--installed doesn't work with the image of a distro. \
             Without it, a disk that has something newer than the image starts that"
            .into());
    };
    let (name, options) = disk_name(mode);
    let system = root().join(format!("target/images/{name}.img"));
    if !system.exists() {
        return Err("nothing is installed yet. Run this once without --installed".into());
    }
    let versions = versions::count(&system)?;
    let disk = root().join("disk.qcow2");
    start(&system, versions, options, &disk, hardware)
}

/// Where GitHub puts the images of KDE, see `.github/workflows/image.yml`.
const KDE_IMAGE: &str = "ghcr.io/luohoa97/minux-kde:latest";

/// Makes an image of the same system that `run` starts.
fn pack_desktop(mode: &Mode, file: &Path) -> Result<()> {
    let tree = desktop(mode, &[])?.into_tree(distro::DEFAULT_SERVICES);
    oci::write(file, "localhost/minux:latest", &[oci::layer(&tree)?])
}

/// All of a system with LXQt or KDE. `with` are directories with more programs.
fn desktop(mode: &Mode, with: &[PathBuf]) -> Result<Distro> {
    build_guest(false, LXQT)?;
    let mut usr = usr()?;
    let (name, services, desktop) = match mode {
        Mode::Kde => {
            let (parts, services) = kde_parts()?;
            ("KDE", services, parts)
        }
        Mode::Gtk => ("LXQt and GTK", lxqt::SERVICES.to_owned(), lxqt::parts()?),
        _ => ("LXQt", lxqt::SERVICES.to_owned(), lxqt::parts()?),
    };
    desktop.add_to_usr(&mut usr)?;
    bundle::add_to_usr(&mut usr)?;
    if matches!(mode, Mode::Gtk) {
        gtk::add_to_usr(&mut usr)?;
    }
    for directory in with {
        add_directory(&mut usr, directory)?;
    }
    let release = usr.iter_mut().find(|entry| entry.path == "lib/os-release");
    if let Some(text) = release.and_then(|entry| entry.contents.as_mut()) {
        // The last one counts.
        text.extend(format!("PRETTY_NAME=\"Minux with {name}\"\n").as_bytes());
    }
    let mut system = system(LXQT, usr, None)?;
    desktop.add_to_system(&mut system);
    system.boot.push((SERVICES.to_owned(), services.into()));
    if matches!(mode, Mode::Kde) {
        system.image = Some(KDE_IMAGE.to_owned());
    }
    Ok(system)
}

/// Puts a program in `/usr`, with what it needs.
fn add_program(usr: &mut Vec<Entry>, name: &str, program: PathBuf, needs: &str) -> Result<()> {
    for (path, file) in [
        (format!("bin/{name}"), program),
        (format!("share/needs/{name}.needs"), root().join(needs)),
    ] {
        let contents = Some(fs::read(file)?);
        usr.push(Entry { path, contents });
    }
    Ok(())
}

/// Puts everything from a directory in `/usr`, which has `bin`, `share/needs` and so on, as
/// in a hatpak. It can't replace anything.
fn add_directory(usr: &mut Vec<Entry>, directory: &Path) -> Result<()> {
    let show = directory.display();
    let new = entries(directory).map_err(|why| format!("{show}: {why}"))?;
    if !new.iter().any(|entry| entry.path.starts_with("bin/")) {
        return Err(format!("{show} has no directory `bin` with a program").into());
    }
    let places = |entry: &Entry| ["bin", "share"].contains(&entry.path.split('/').next().unwrap());
    for entry in new.into_iter().filter(places) {
        match usr.iter().find(|other| other.path == entry.path) {
            None => usr.push(entry),
            // Both have this directory.
            Some(other) if other.contents.is_none() && entry.contents.is_none() => {}
            Some(_) => return Err(format!("{show}: Minux already has {}", entry.path).into()),
        }
    }
    Ok(())
}

/// Each distro has its own disk, because the settings on it are for that one.
fn run_distro(file: &Path, hardware: Hardware) -> Result<()> {
    let (system, versions, options) = distro_image(file, "")?;
    let disk = root().join(format!("disk-{}.qcow2", distro_name(file)?));
    start(&system, versions, options, &disk, hardware)
}

fn start(
    system: &Path,
    versions: usize,
    options: &str,
    disk: &Path,
    (cores, gpu, memory): Hardware,
) -> Result<()> {
    // Easton and the shell without windows draw to the bootloader's picture, which is
    // smaller with a card for virtual machines.
    let has_desktop = own_programs(options)
        .iter()
        .any(|name| DESKTOPS.contains(name));
    let window = gpu.then(|| shared_window(has_desktop)).transpose()?;
    prepare_disk(disk)?;
    let mut qemu = qemu(
        None,
        &format!("{memory}G"),
        cores.unwrap_or_else(usual_cores),
        true,
        match has_desktop {
            _ if gpu => Gpu::Shared,
            true => Gpu::Flat,
            false => Gpu::None,
        },
        &[Drive::writable(disk), Drive::bootable(system)],
    );
    if let Some(zone) = zone::of_this_computer() {
        zone::add(&mut qemu, &zone);
    }
    network::add_real(&mut qemu);
    let _tpm = if tpm::is_there() {
        let socket = control_socket(system).with_extension("tpm");
        Some(tpm::Tpm::add(&mut qemu, disk, socket)?)
    } else {
        println!("There is no swtpm here, so Minux has no TPM.");
        if tpm::directory(disk).exists() {
            println!("Encrypted homes that need it only open with their recovery keys.");
        }
        None
    };
    if !sound::add_real(&mut qemu) {
        println!("QEMU can't play sound here, so Minux is silent.");
    }
    if can_use_kvm() {
        // Tried in this order.
        qemu.args(["-accel", "kvm", "-accel", "tcg"]);
    } else {
        println!("This computer's KVM isn't available, so QEMU emulates the CPU. That's slower.");
    }
    if options == HEADLESS_OPTIONS {
        let log = system.with_extension("log");
        println!("Booting Minux without a screen. Press Ctrl-A then X to quit.");
        println!("The kernel's log is in {}.", log.display());
        return check(
            qemu.args(["-display", "none"])
                .args(["-chardev", "stdio,mux=on,signal=off,id=terminal"])
                .arg("-serial")
                .arg(format!("file:{}", log.display()))
                .args([
                    "-serial",
                    "chardev:terminal",
                    "-monitor",
                    "chardev:terminal",
                ]),
        );
    }
    if let Some(window) = window {
        qemu.args(["-display", window]);
    }
    if can_open_windows() {
        println!("Booting Minux. Close its window to quit.");
        if versions > 1 {
            println!(
                "The menu has the last {versions} versions. Enter starts the newest right away."
            );
        }
    } else {
        println!("Booting Minux without a window. Press Ctrl-A then X to quit.");
        qemu.args(["-display", "none"]);
    }
    // Both serial ports and QEMU's own prompt share the terminal.
    check(
        qemu.args(["-chardev", "stdio,mux=on,signal=off,id=terminal"])
            .args(["-serial", "chardev:terminal", "-serial", "chardev:terminal"])
            .args(["-monitor", "chardev:terminal"]),
    )
}

/// Makes the user's disk if there is none, with everything from one that an older version of this
/// made, if there is that.
fn prepare_disk(disk: &Path) -> Result<()> {
    if disk.exists() {
        return Ok(());
    }
    let old = disk.with_extension("img");
    if !old.exists() {
        disk::create(disk)?;
        println!("Made an empty disk for Minux: {}", disk.display());
        return Ok(());
    }
    println!("Moving your files to a larger disk ...");
    disk::move_old(&old, disk).map_err(|why| {
        let old = old.display();
        format!("can't move {old} to a larger disk, so it stays as it is: {why}")
    })?;
    println!("Everything is in {} now.", disk.display());
    println!(
        "{} is still as it was, and Minux doesn't use it any more. Delete it once you have seen \
         that all your files are there.",
        old.display()
    );
    Ok(())
}

/// QEMU's name for a window that the GPU of this computer draws to.
fn shared_window(has_desktop: bool) -> Result<&'static str> {
    if !has_desktop {
        return Err("--gpu only works with the desktops of Weston, labwc and KDE".into());
    }
    if !can_open_windows() {
        return Err("--gpu needs a window, and this terminal can't open any".into());
    }
    if !qemu_has("-device", "\"virtio-vga-gl\"") {
        return Err(
            "this QEMU can't share the GPU. Fedora has that in the package qemu-device-display-virtio-vga-gl"
                .into(),
        );
    }
    // It lists one per line. QEMU often crashes with GTK's window if the driver restarts,
    // because it draws from the wrong thread then. With SDL's, that's rare.
    let windows = [("sdl\n", "sdl,gl=on"), ("gtk\n", "gtk,gl=on")];
    let found = windows.iter().find(|(name, _)| qemu_has("-display", name));
    Ok(found.ok_or("this QEMU can't open windows")?.1)
}

/// Where tests draw in 3D, without a window that anyone sees.
struct Hidden {
    display: &'static str,
    /// A screen that is only in memory, for QEMU's window.
    screen: Option<(Child, String)>,
}

impl Hidden {
    /// None if this computer can't do that.
    fn find() -> Option<Self> {
        let mut hidden = Self {
            display: "egl-headless",
            screen: None,
        };
        if hidden.works() {
            return Some(hidden);
        }
        // That takes a real GPU. Without one, Mesa draws on the CPU, but only for a window.
        let mut screen = Command::new("Xvfb")
            .args(["-displayfd", "1", "-screen", "0", "1280x800x24"])
            .args(["-nolisten", "tcp"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut number = String::new();
        // It says its number once it's ready.
        let output = screen.stdout.take().expect("it's a pipe");
        let read = BufReader::new(output).read_line(&mut number);
        hidden.display = "sdl,gl=on";
        hidden.screen = Some((screen, format!(":{}", number.trim())));
        (read.is_ok() && hidden.works()).then_some(hidden)
    }

    fn add(&self, qemu: &mut Command) {
        qemu.args(["-display", self.display]);
        if let Some((_, name)) = &self.screen {
            qemu.env("DISPLAY", name)
                .env("SDL_VIDEODRIVER", "x11")
                .env_remove("WAYLAND_DISPLAY");
        }
    }

    /// Whether QEMU starts like that. It stops before it runs anything.
    fn works(&self) -> bool {
        let mut qemu = Command::new("qemu-system-x86_64");
        qemu.args(["-machine", "q35", "-nodefaults", "-S", "-monitor", "stdio"])
            .args(["-device", "virtio-vga-gl"]);
        self.add(&mut qemu);
        let child = qemu
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = child else {
            return false;
        };
        let mut monitor = child.stdin.take().expect("it's a pipe");
        // If it ended already, its status says so.
        let _ = writeln!(monitor, "quit");
        child.wait().is_ok_and(|status| status.success())
    }
}

impl Drop for Hidden {
    fn drop(&mut self) {
        if let Some((screen, _)) = &mut self.screen {
            let _ = screen.kill();
            let _ = screen.wait();
        }
    }
}

/// Runs the Kani proofs, one per CPU at a time.
fn verify() -> Result<()> {
    check(Command::new("cargo").current_dir(root()).args([
        "kani",
        "--package",
        "kcore",
        "--package",
        "elf",
        "-j",
        "--output-format",
        "terse",
    ]))
}

/// Runs the tests whose name contains `name`, or the only one that is called `=name`. `cores`
/// overrides how many CPUs each has.
fn test(name: &str, cores: Option<usize>) -> Result<()> {
    let is_wanted = |test: &&Test| match name.strip_prefix('=') {
        Some(name) => test.name == name,
        None => test.name.contains(name),
    };
    let mut tests: Vec<_> = TESTS.iter().filter(is_wanted).collect();
    if name.is_empty() && !qt::is_built() {
        println!("Leaving out the test of Qt. `cargo xtask test qt` builds Qt first.");
        tests.retain(|test| !test.qt_test);
    }
    let shares = |test: &&Test| test.gpu == Gpu::Shared;
    let hidden = tests.iter().any(shares).then(Hidden::find).flatten();
    if hidden.is_none() && tests.iter().any(shares) {
        println!("Leaving out the test of 3D. It needs QEMU's virtio-vga-gl, and a GPU or Xvfb.");
        tests.retain(|test| !shares(test));
    }
    if tests.iter().any(|test| test.tpm) && !tpm::is_there() {
        println!("Leaving out the tests of the TPM. They need swtpm, and QEMU's tpm-crb.");
        tests.retain(|test| !test.tpm);
    }
    // Some of these have C code.
    clang::get()?;
    check(Command::new(env!("CARGO")).current_dir(root()).args([
        "test",
        "--quiet",
        "--package",
        "kcore",
        "--package",
        "elf",
        "--package",
        "wayland",
        "--package",
        "easton-core",
        "--package",
        "snake-game",
        "--package",
        "files-core",
        "--package",
        "start-page",
        "--package",
        "ext2",
        "--package",
        "luks",
        "--package",
        "shani",
        "--package",
        "homes",
        "--package",
        "aesni",
        "--package",
        "accounts-core",
        "--package",
        "accounts-protocol",
        "--package",
        "tpm-core",
        "--package",
        "service-list",
        "--package",
        "vt",
        "--package",
        "store",
        "--package",
        "signed",
        "--package",
        "hatpak-core",
        "--package",
        "net-core",
        "--package",
        "bus-core",
        "--package",
        "sessiond-core",
        "--package",
        "memory-core",
        "--package",
        "sound-core",
        "--package",
        "picker-core",
        "--package",
        "portal-core",
        "--package",
        "accounts-core",
        "--package",
        "permissions-core",
        "--package",
        "gpu-core",
        "--package",
        "service-list",
        "--package",
        "build-c",
        "--package",
        "commands",
        "--package",
        "system-core",
        "--package",
        "system-image",
        "--package",
        "xtask",
    ]))?;
    let mut more: Vec<_> = tests
        .iter()
        .flat_map(|test| test.own_programs())
        .copied()
        .collect();
    more.sort_unstable();
    more.dedup();
    build_guest(true, &more)?;
    make_system_disk()?;
    if tests.iter().any(|test| test.hatpaks) {
        let (fish, snake) = (fs::read(built("fish"))?, fs::read(built("snake"))?);
        let mut files = hatpak::for_tests(&fish, &snake)?;
        let own = tests.iter().flat_map(|test| test.own_hatpaks);
        for name in own.collect::<BTreeSet<_>>() {
            files.push(hatpak::own_for_tests(name)?);
        }
        files.push((
            "/song.mp3".to_owned(),
            include_bytes!("../song.mp3").to_vec(),
        ));
        files.push((
            "/clip.mp4".to_owned(),
            include_bytes!("../clip.mp4").to_vec(),
        ));
        internet::add_files(files);
    }
    let isos = tests
        .iter()
        .map(|test| {
            let name = format!("test-{}", test.name);
            match test.is_installed() {
                true => test_disk(&name, test),
                false => {
                    let trusted = test.trusts_fake.then(internet::authority);
                    image(&name, test, trusted)
                }
            }
        })
        .collect::<Result<Vec<_>>>()?;
    // Each test is its own virtual machine, so they run in parallel. No more than there
    // are CPUs, or the time limit would measure how busy this computer is. Those with
    // several CPUs rarely use all of them.
    let cpus = thread::available_parallelism().map_or(1, usize::from);
    let cpus = cpus.div_ceil(cores.unwrap_or(1).min(2));
    let next = AtomicUsize::new(0);
    let mut results: Vec<(usize, Result<()>)> = thread::scope(|scope| {
        let workers: Vec<_> = (0..cpus)
            .map(|_| {
                scope.spawn(|| {
                    let mut results = Vec::new();
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(test) = tests.get(i) else {
                            return results;
                        };
                        let cores = cores.filter(|_| !test.fixed_cores);
                        let cores = cores.unwrap_or(test.cores);
                        let result = run_test(test, &isos[i], cores, hidden.as_ref());
                        if let Err(error) = &result {
                            eprintln!("{} failed: {error}", test.name);
                        }
                        results.push((i, result));
                    }
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("test thread panicked"))
            .collect()
    });
    results.sort_by_key(|(i, _)| *i);
    let mut failed = 0;
    for (test, (_, result)) in tests.iter().zip(results) {
        let result = result.and_then(|()| match test.name.ends_with(slow!()) {
            true => compare_paths(test.name),
            false => Ok(()),
        });
        match result {
            Ok(()) => println!("PASS {}", test.name),
            Err(error) => {
                failed += 1;
                println!("FAIL {}: {error}", test.name);
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} of {} tests failed", tests.len()).into());
    }
    println!("{} tests passed", tests.len());
    Ok(())
}

/// The disk that a test starts from.
fn test_disk(name: &str, test: &Test) -> Result<PathBuf> {
    let disk = root().join("target/images").join(format!("{name}.img"));
    let _ = fs::remove_file(&disk);
    if test.distro {
        return example_distro(name);
    }
    if test.updates {
        return updates::disk_for_test(name);
    }
    let add = |title, change: &str| {
        let mut usr = usr()?;
        if test.gtk {
            gtk::add_to_usr(&mut usr)?;
        }
        let mut add_program =
            |name: &str, program: PathBuf, needs: &str| add_program(&mut usr, name, program, needs);
        if test.c_example {
            add_program("hello", sysroot::example()?, "examples/c/hello.needs")?;
        }
        let desktop = match test.name.split('-').next() {
            Some("lxqt") => Some(lxqt::parts()?),
            Some("kde") => Some(kde_parts()?.0),
            _ => None,
        };
        if test.qt_test {
            add_program("qt-test", qt::test_program()?, "user/qt/test/qt-test.needs")?;
        }
        if test.rust_example {
            add_program("words", toolchain::example()?, "examples/rust/words.needs")?;
        }
        if test.glib_test {
            add_program(
                "spawn-test",
                gtk::spawn_test()?,
                "user/gtk/test/spawn-test.needs",
            )?;
        }
        if test.plasma_bus {
            let program = sysroot::bus_test("user/kde/test/plasma-bus.c")?;
            for (name, lines) in [
                ("plasma-bus", kde::bus_lines("plasmashell")?),
                ("any-bus", "bus talk *\n".to_owned()),
            ] {
                let needs = format!("target/{name}.needs");
                fs::write(root().join(&needs), format!("console\nmemory\n{lines}"))?;
                add_program(name, program.clone(), &needs)?;
            }
        }
        if test.bus_test {
            let program = sysroot::bus_test("user/sessiond/test/session-test.c")?;
            let needs = "user/sessiond/test/session-test.needs";
            add_program("session-test", program, needs)?;
            let program = sysroot::bus_test("user/dbus/test/bus-test.c")?;
            for name in ["bus-server", "bus-client", "bus-spy"] {
                let needs = format!("user/dbus/test/{name}.needs");
                add_program(name, program.clone(), &needs)?;
            }
        }
        if test.cxx_test {
            add_program(
                "cxx-test",
                sysroot::cxx_test()?,
                "user/cxx/test/cxx-test.needs",
            )?;
        }
        if test.library_test {
            let (program, libraries) = sysroot::library_test()?;
            let needs = "user/libc/test/libraries/library-test.needs";
            add_program("library-test", program, needs)?;
            for library in libraries {
                let name = library.file_name().expect("it's a file");
                usr.push(Entry {
                    path: format!("lib/{}", name.to_string_lossy()),
                    contents: Some(fs::read(&library)?),
                });
            }
        }
        if let Some(desktop) = &desktop {
            desktop.add_to_usr(&mut usr)?;
            bundle::add_to_usr(&mut usr)?;
        }
        for entry in &mut usr {
            if entry.path == "lib/os-release"
                && let Some(contents) = &mut entry.contents
            {
                contents.extend(change.as_bytes());
            }
        }
        // So that the test sees the menu.
        let settings = "serial: yes\n";
        let trusted = test.trusts_fake.then(internet::authority);
        let mut system = system(test.own_programs(), usr, trusted)?;
        if let Some(desktop) = &desktop {
            desktop.add_to_system(&mut system);
        }
        if let Some(services) = test.services {
            system.boot.push((SERVICES.to_owned(), services.into()));
        }
        install(name, new_version(test.options, system, title)?, settings)
    };
    if test.versions {
        add("Minux before", "VERSION=before\n")?;
        add("Minux after", "VERSION=after\n")?;
    } else {
        add("Minux", "")?;
    }
    Ok(disk)
}

/// Makes the disk of the distro in `examples/distro/`. Does the same as its Containerfile,
/// so that tests don't need Podman.
///
/// It gets a key that nothing else uses, and comes in a second version, which the disk has
/// to take because it's signed.
fn example_distro(name: &str) -> Result<PathBuf> {
    let base = base_tree()?;
    let private = Sha256::digest(name).into();
    let public = format!("{}\n", signed::to_hex(&signed::public_key(&private)));
    let own = entries(&root().join("examples/distro"))?.into_iter();
    let own = own.filter(|entry| entry.path != "Containerfile");
    let own = own.map(|Entry { path, contents }| {
        let node = contents.map_or(oci::Node::Directory, oci::Node::File);
        (path, node)
    });
    let mut own: oci::Tree = own.collect();
    let node = |text: &str| oci::Node::File(text.into());
    own.insert("usr/lib/minux/key".to_owned(), node(&public));
    let mut layers = vec![base, own];
    let images = root().join("target/images");
    fs::create_dir_all(&images)?;
    let file = images.join(format!("{name}.tar"));
    let key = images.join(format!("{name}.key"));
    fs::write(&key, keys::private_text(&private))?;
    let _ = fs::remove_file(images.join(format!("distro-{name}.img")));
    let add = |layers: &[oci::Tree]| {
        let layers = layers.iter().map(oci::layer).collect::<Result<Vec<_>>>()?;
        oci::write(&file, "localhost/example:latest", &layers)?;
        sign_distro(&file, &key)?;
        // So that the test sees the menu.
        distro_image(&file, "serial: yes\n")
    };
    add(&layers)?;
    // One more than the desktop has.
    let services = concat!(
        include_str!("../../user/init/weston.services"),
        "\nservice extra\nprogram adder\nframes 64\nkeep answering\n"
    );
    let change = [
        ("usr/lib/minux/services", services),
        ("etc/hostname", "newer\n"),
        ("etc/xdg/weston/weston.ini", "[shell\n"),
    ]
    .map(|(path, text)| (path.to_owned(), node(text)));
    layers.push(change.into());
    let (disk, versions, _) = add(&layers)?;
    if versions != 2 {
        return Err("the disk didn't keep both versions".into());
    }
    for file in [&file, &signature_path(&file), &key] {
        fs::remove_file(file)?;
    }
    Ok(disk)
}

fn run_test(test: &Test, iso: &Path, cores: usize, hidden: Option<&Hidden>) -> Result<()> {
    let mut disk = iso.with_extension("disk");
    let _ = fs::remove_file(&disk);
    tpm::remove(&disk)?;
    let damaged = iso.with_extension("system");
    let mut disks = Vec::new();
    if test.disk {
        disk::create_old(&disk)?;
        if test.old_home {
            disk::add_old_home(&disk)?;
            // As `run` does it with a disk from before.
            let new = iso.with_extension("qcow2");
            disk::move_old(&disk, &new)?;
            fs::remove_file(&disk)?;
            disk = new;
        }
        if test.old_icon {
            disk::add_old_icon(&disk)?;
        }
        disks.push(Drive::writable(&disk));
    }
    let system = system_disk();
    if test.is_installed() {
        disks.push(Drive {
            // Only then something changes the versions on it.
            read_only: !test.updates,
            ..Drive::bootable(iso)
        });
    } else if test.damages_system {
        let release = fs::read(root().join("image/usr/lib/os-release"))?;
        disk::copy_with_damage(&system, &damaged, &release)?;
        disks.push(Drive::read_only(&damaged));
    } else if test.system {
        disks.push(Drive::read_only(&system));
    }
    let run = |expected| {
        boot_test(test, iso, cores, hidden, &disks, expected)?;
        match test.disk {
            true => disk::check(&disk, test.crashes_disk),
            false => Ok(()),
        }
    };
    run(test.output)?;
    if !test.second_run.is_empty() {
        run(test.second_run)?;
    }
    let numbers = |before: &str| -> Result<Vec<u32>> {
        let log = fs::read(iso.with_extension("log"))?;
        let log = String::from_utf8_lossy(&log).into_owned();
        // The last line can be incomplete.
        let lines = log
            .split_inclusive('\n')
            .filter(|line| line.ends_with('\n'));
        let numbers = lines.filter_map(|line| line.split_once(before)?.1.trim().parse().ok());
        Ok(numbers.collect())
    };
    for _ in 0..test.cuts {
        let saved = numbers("demo: saved ")?.pop();
        run(test.output)?;
        let found = numbers("demo: found ")?.pop();
        if found < saved {
            return Err(format!("{saved:?} was saved, but only {found:?} was there").into());
        }
    }
    if test.disk {
        disk::check_hidden(&disk, test.hidden)?;
        tpm::remove(&disk)?;
        fs::remove_file(&disk)?;
    }
    if test.damages_system {
        fs::remove_file(&damaged)?;
    }
    Ok(())
}

fn boot_test(
    test: &Test,
    iso: &Path,
    cores: usize,
    hidden: Option<&Hidden>,
    disks: &[Drive],
    expected: &[&str],
) -> Result<()> {
    let log = iso.with_extension("log");
    let second_log = iso.with_extension("second.log");
    let complaints = iso.with_extension("qemu.log");
    // QEMU empties them too, but `Log` could read the last run's before that.
    for log in [&log, &second_log] {
        fs::write(log, "")?;
    }
    let socket = control_socket(iso);
    let memory = match test.own_programs() {
        _ if test.services == Some(kde::SERVICES) => MEMORY,
        _ if test.as_run => SMALLER_MEMORY,
        // A program outside `/usr/bin` gets only a quarter of it.
        _ if test.hatpaks => WESTON_MEMORY,
        _ if [ONE_DESKTOP, FRAGILE_DESKTOP, TWO_FISHES].contains(&test.options) => WESTON_MEMORY,
        programs
            if [
                WESTON,
                LABWC,
                LXQT,
                LABWC_AND_C_TESTS,
                WESTON_AND_C_TESTS,
                HOME_TESTS,
            ]
            .contains(&programs) =>
        {
            WESTON_MEMORY
        }
        _ => TEST_MEMORY,
    };
    let cd = (!test.is_installed()).then_some(iso);
    let has_desktop = test
        .own_programs()
        .iter()
        .any(|name| DESKTOPS.contains(name));
    let mut qemu = qemu(
        cd,
        memory,
        cores,
        test.absolute_mouse,
        match test.gpu {
            Gpu::None if test.graphics_card && has_desktop => Gpu::Flat,
            gpu => gpu,
        },
        disks,
    );
    zone::add(&mut qemu, TEST_ZONE);
    let socket_of_tpm = socket.with_extension("tpm");
    let _tpm = test
        .tpm
        .then(|| tpm::Tpm::add(&mut qemu, &iso.with_extension("disk"), socket_of_tpm))
        .transpose()?;
    let _internet = test
        .network
        .connect(&mut qemu, &socket.with_extension("net"))?;
    if test.fast && can_use_kvm() {
        qemu.args(["-accel", "kvm", "-accel", "tcg"]);
    }
    let recording = iso.with_extension("wav");
    if !matches!(test.sound, Sound::None) {
        let _ = fs::remove_file(&recording);
        sound::add_file(&mut qemu, &recording);
    }
    match hidden.filter(|_| test.gpu == Gpu::Shared) {
        // Nobody can watch such a screen over VNC.
        Some(hidden) => hidden.add(&mut qemu),
        None => {
            qemu.args(["-display", "none"])
                .arg("-vnc")
                .arg(format!("unix:{}", viewer_socket(iso).display()));
        }
    }
    let mut qemu = qemu
        .arg("-qmp")
        .arg(format!("unix:{},server=on,wait=off", socket.display()))
        .arg("-serial")
        .arg(format!("file:{}", log.display()))
        .arg("-serial")
        .arg("chardev:second")
        .arg("-chardev")
        .arg(format!(
            "socket,id=second,server=on,wait=off,path={},logfile={}",
            serial_socket(iso).display(),
            second_log.display(),
        ))
        .args(["-monitor", "stdio"])
        .args((!test.reboots).then_some("-no-reboot"))
        .args(["-device", "isa-debug-exit,iobase=0xf4,iosize=0x04"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&complaints)?)
        .spawn()
        .map_err(|e| format!("qemu-system-x86_64: {e}"))?;
    let desktops = [Some(lxqt::SERVICES), Some(kde::SERVICES)];
    let once = if test.qt_test || desktops.contains(&test.services) {
        QT_TIMEOUT
    } else if test.slow {
        SLOW_TIMEOUT
    } else {
        TEST_TIMEOUT
    };
    let end = Instant::now() + if test.reboots { once * 2 } else { once };

    let mut monitor = qemu.stdin.take().expect("it's a pipe");
    // Stays connected, because QEMU could lose text otherwise.
    let mut serial = None;
    let steps = test.steps.iter().try_for_each(|step| {
        // Ends early if QEMU does.
        step.run(&mut monitor, iso, &log, &mut serial, || {
            Instant::now() < end && matches!(qemu.try_wait(), Ok(None))
        })
    });
    let status = loop {
        if let Some(status) = qemu.try_wait()? {
            break Some(status);
        }
        if Instant::now() > end || steps.is_err() {
            qemu.kill()?;
            qemu.wait()?;
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };

    // QEMU removes it too, unless it was killed.
    let _ = fs::remove_file(&socket);
    let _ = fs::remove_file(serial_socket(iso));
    let _ = fs::remove_file(viewer_socket(iso));
    let output = String::from_utf8_lossy(&fs::read(&log)?).into_owned();
    let complaints = String::from_utf8_lossy(&fs::read(&complaints)?).into_owned();
    // If QEMU ended, that's why nothing else happened, and only QEMU says what was wrong.
    let ended = status.map_or(String::new(), |status| {
        format!(
            "QEMU ended with {status}, and said {:?}; ",
            complaints.trim()
        )
    });
    steps.map_err(|error| format!("{ended}{error}, serial output:\n{output}"))?;
    let Some(status) = status else {
        return Err(format!("timed out, serial output:\n{output}").into());
    };
    if status.code() != Some(test.exit) {
        return Err(format!("{ended}expected {}, serial output:\n{output}", test.exit).into());
    }
    contains_in_order(&output, expected)?;
    let second = String::from_utf8_lossy(&fs::read(&second_log)?).into_owned();
    contains_in_order(&second, test.second_output)?;
    match test.sound {
        Sound::None => Ok(()),
        Sound::Tones(tones) => sound::check_tones(&recording, tones),
        Sound::Doom(name) => {
            let data = fs::read(doom::data()?)?;
            sound::check_doom(&recording, &data, name)
        }
    }
}

fn contains_in_order(output: &str, expected: &[&str]) -> Result<()> {
    let mut rest = output;
    for expected in expected {
        let Some(at) = rest.find(expected) else {
            return Err(format!("missing {expected:?} in serial output:\n{output}").into());
        };
        rest = &rest[at + expected.len()..];
    }
    Ok(())
}

/// What [`check_image`] looks at. It knows no places or exact colors, so that a new look
/// doesn't stop an image. The test `kde` is for those.
const IMAGE: Test = Test {
    name: "image",
    options: WESTON_OPTIONS,
    gpu: Gpu::Flat,
    services: Some(kde::SERVICES),
    // QEMU's emulated CPU crashes programs that a real one doesn't, see `check_image`.
    fast: true,
    steps: &[
        Log("init: launcher is ready"),
        Log("init: started plasmashell"),
        // Only Plasma's wallpaper has that many. Without it, KWin shows black.
        Colors(1000),
        // For what crashes a little later.
        Pause(15_000),
        Colors(1000),
        Quit,
    ],
    ..Test::AS_RUN
};

/// What [`speed`] runs.
const SPEED: Test = Test {
    name: "speed",
    options: "exit argument=73",
    system: true,
    disk: true,
    fast: true,
    slow: true,
    output: &["init: demo finished: Exited(0)"],
    ..Test::DEFAULT
};

/// Measures how fast files are, and says so.
fn speed() -> Result<()> {
    build_guest(false, &[])?;
    make_system_disk()?;
    if !can_use_kvm() {
        println!("This computer's KVM isn't available, so these numbers say little.");
    }
    let iso = image(SPEED.name, &SPEED, None)?;
    run_test(&SPEED, &iso, SPEED.cores, None)?;
    let log = fs::read(iso.with_extension("log"))?;
    for line in String::from_utf8_lossy(&log).lines() {
        if let Some(line) = line.strip_prefix("speed: ") {
            println!("{line}");
        }
    }
    Ok(())
}

/// Boots the image of a whole desktop once. It has to draw its desktop, and nothing may crash.
///
/// Without KVM, KWin sometimes crashes although nothing is wrong with it. The instruction
/// `cvtdq2pd` reads 8 bytes, but QEMU reads 16, up to version 11 at least. That's a page fault if
/// those 8 are the last of a page and nothing comes after it, as with a list of rectangles at the
/// end of the heap.
fn check_image(file: &Path) -> Result<()> {
    if !can_use_kvm() {
        println!("This computer's KVM isn't available, so a crash can be QEMU's fault.");
    }
    let name = "check-image";
    let _ = fs::remove_file(root().join(format!("target/images/{name}.img")));
    let (disk, ..) = install_distro(file, name, "")?;
    run_test(&IMAGE, &disk, IMAGE.cores, None)?;
    let log = fs::read(disk.with_extension("log"))?;
    let log = String::from_utf8_lossy(&log);
    match crashes(&log) {
        crashed if crashed.is_empty() => Ok(()),
        // All of the log, because it says where a program died, and what was going on then.
        crashed => Err(format!("something crashed:\n{}\n\n{log}", crashed.join("\n")).into()),
    }
}

/// The lines in which init says that a service ended on its own. Those that say that all is well,
/// such as the picture that covers the desktop while it starts, are done.
fn crashes(log: &str) -> Vec<&str> {
    let is_crash = |line: &&str| {
        line.strip_prefix("init: ").is_some_and(|line| {
            let restarted =
                line.starts_with("restarting ") && !line.ends_with(": a user logged in");
            restarted
                || line.starts_with("giving up on ")
                || (line.contains(" finished: ") && !line.ends_with(": Exited(0)"))
        })
    };
    log.lines().filter(is_crash).collect()
}

/// Checks that an IPC test gave the same results with and without the fast path,
/// and that it did take the fast path.
fn compare_paths(slow: &str) -> Result<()> {
    let images = root().join("target/images");
    let read = |name: &str| fs::read_to_string(images.join(format!("test-{name}.log")));
    let (fast, slow) = (read(slow.trim_end_matches(slow!()))?, read(slow)?);
    let results = |log: &str| -> Vec<String> {
        let lines = log.lines().filter(|line| line.starts_with("result:"));
        lines.map(str::to_owned).collect()
    };
    if results(&fast).is_empty() || results(&fast) != results(&slow) {
        return Err(format!("different results:\n{fast}\nand on the slow path:\n{slow}").into());
    }
    if fast.contains("\n0 fast switches") {
        return Err("the fast path was never taken".into());
    }
    Ok(())
}

/// Where a test's QEMU takes commands that its text prompt doesn't have. The path of
/// a socket must be short.
fn serial_socket(iso: &Path) -> PathBuf {
    control_socket(iso).with_extension("serial")
}

fn control_socket(iso: &Path) -> PathBuf {
    let name = iso.file_stem().unwrap_or_default().to_string_lossy();
    env::temp_dir().join(format!("minux-{}-{name}", std::process::id()))
}

/// Moves the pointer to these pixels, one right after the other, as QEMU's window does.
fn point(iso: &Path, places: impl Iterator<Item = (u32, u32)>) -> Result<()> {
    let mut socket = UnixStream::connect(control_socket(iso))?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut answers = BufReader::new(socket.try_clone()?).lines();
    let axis = |name, place: u32, size: u32| {
        let value = place * 0x7fff / size;
        format!(r#"{{"type":"abs","data":{{"axis":"{name}","value":{value}}}}}"#)
    };
    let moves = places.map(|(x, y)| {
        let (x, y) = (axis("x", x, 1280), axis("y", y, 800));
        format!(r#"{{"execute":"input-send-event","arguments":{{"events":[{x},{y}]}}}}"#)
    });
    let hello = r#"{"execute":"qmp_capabilities"}"#.to_owned();
    // It says hello first.
    answers.next().ok_or("QEMU closed the socket")??;
    for command in iter::once(hello).chain(moves) {
        writeln!(socket, "{command}")?;
        let answer = answers.next().ok_or("QEMU closed the socket")??;
        if !answer.contains("return") {
            return Err(format!("QEMU refused to move the mouse: {answer}").into());
        }
    }
    Ok(())
}

/// How long the pointer usually takes to be where the mouse is after a quick movement, in
/// milliseconds. Both places must be on the wallpaper.
fn follow(monitor: &mut impl Write, iso: &Path) -> Result<u128> {
    const PLACES: [(u32, u32); 2] = [(150, 300), (250, 500)];
    let mut times = [0; 24];
    let mut look = |(x, y): (u32, u32)| -> Result<u32> {
        // A bit further than its tip.
        Ok(Picture::take(monitor, iso)?.pixel(x as usize + 2, y as usize + 5))
    };
    point(iso, iter::once(PLACES[1]))?;
    thread::sleep(Duration::from_secs(2));
    for (i, time) in times.iter_mut().enumerate() {
        let place = PLACES[i % 2];
        let before = look(place)?;
        const STEPS: u32 = 100;
        let from = PLACES[(i + 1) % 2];
        let between = |from, to, step| (from * (STEPS - step) + to * step) / STEPS;
        let way = (1..=STEPS).map(|step| {
            let [x, y] = [(from.0, place.0), (from.1, place.1)];
            (between(x.0, x.1, step), between(y.0, y.1, step))
        });
        point(iso, way)?;
        let start = Instant::now();
        while look(place)? == before {
            if start.elapsed() > Duration::from_secs(5) {
                return Err("the pointer never got there".into());
            }
        }
        *time = start.elapsed().as_millis();
        thread::sleep(Duration::from_millis(100));
    }
    times.sort_unstable();
    println!("the mouse, in ms: {times:?}");
    Ok(times[times.len() / 2])
}

/// Changes the size of the window that shows the screen, like dragging its corner. Tests
/// have no window, but QEMU treats someone who watches over VNC in the same way.
fn resize(iso: &Path, width: u16, height: u16) -> Result<()> {
    let socket = UnixStream::connect(viewer_socket(iso))?;
    socket.set_read_timeout(Some(Duration::from_secs(5)))?;
    let read = |count: usize| -> Result<Vec<u8>> {
        let mut bytes = vec![0; count];
        (&socket).read_exact(&mut bytes)?;
        Ok(bytes)
    };
    let write = |bytes: &[u8]| (&socket).write_all(bytes);
    // The version, no password, and that others may watch too.
    let version = read(12)?;
    write(&version)?;
    let kinds = read(1)?[0];
    read(kinds.into())?;
    write(&[1])?;
    if read(4)? != [0; 4] {
        return Err("QEMU lets nobody watch".into());
    }
    write(&[1])?;
    let screen = read(24)?;
    let name = u32::from_be_bytes(screen[20..].try_into()?);
    read(name as usize)?;
    // SetDesktopSize, with one screen that is as large.
    let [[a, b], [c, d]] = [width, height].map(u16::to_be_bytes);
    let mut message = vec![251, 0, a, b, c, d, 1, 0];
    message.extend([0; 8]);
    message.extend([a, b, c, d, 0, 0, 0, 0]);
    write(&message)?;
    // QEMU forgets what it didn't read when this hangs up.
    thread::sleep(Duration::from_millis(200));
    Ok(())
}

fn viewer_socket(iso: &Path) -> PathBuf {
    control_socket(iso).with_extension("vnc")
}

/// A disk for the virtual machine.
struct Drive<'a> {
    path: &'a Path,
    read_only: bool,
    boots: bool,
}

impl<'a> Drive<'a> {
    fn writable(path: &'a Path) -> Self {
        Self {
            path,
            read_only: false,
            boots: false,
        }
    }

    /// QEMU makes sure that nothing changes it.
    fn read_only(path: &'a Path) -> Self {
        Self {
            read_only: true,
            ..Self::writable(path)
        }
    }

    /// The computer starts from this. `system` changes the versions on it.
    fn bootable(path: &'a Path) -> Self {
        Self {
            boots: true,
            ..Self::writable(path)
        }
    }
}

/// Whether QEMU's help for an option contains this. Some systems have parts of QEMU in
/// packages of their own.
fn qemu_has(option: &str, part: &str) -> bool {
    let output = Command::new("qemu-system-x86_64")
        .args([option, "help"])
        .output();
    output.is_ok_and(|output| String::from_utf8_lossy(&output.stdout).contains(part))
}

/// Whether this QEMU has the graphics card for virtual machines.
fn has_graphics_card() -> bool {
    static ANSWER: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| qemu_has("-device", "\"virtio-vga\""));
    *ANSWER
}

/// Starts from the CD if there is one, and otherwise from the disk that is bootable.
fn qemu(
    iso: Option<&Path>,
    memory: &str,
    cores: usize,
    absolute_mouse: bool,
    gpu: Gpu,
    disks: &[Drive],
) -> Command {
    let mut command = Command::new("qemu-system-x86_64");
    match gpu {
        Gpu::Shared => {
            command.args(["-vga", "none", "-device", "virtio-vga-gl"]);
        }
        Gpu::Flat if has_graphics_card() => {
            command.args(["-vga", "virtio"]);
        }
        _ => {}
    }
    command
        .args([
            "-machine",
            // Has the absolute mouse. Without it, there is only a PS/2 one.
            if absolute_mouse {
                "q35,vmport=on"
            } else {
                "q35,vmport=off"
            },
            "-cpu",
            // Every real CPU with AES has the others too, and browsers count on that. No AVX,
            // since the kernel doesn't keep those registers when it switches threads.
            "qemu64,+smep,+smap,+rdrand,+aes,+pclmulqdq,+ssse3,+sse4.1,+sse4.2,+popcnt,+sha-ni",
            "-smp",
            &cores.to_string(),
            "-m",
            memory,
        ])
        .args(["-net", "none"]);
    if let Some(iso) = iso {
        command.arg("-cdrom").arg(iso);
    }
    for (i, drive) in disks.iter().enumerate() {
        let Drive {
            path,
            read_only,
            boots,
        } = drive;
        // A comma in the path would end it otherwise.
        let name = path.display().to_string().replace(',', ",,");
        let format = if qcow2::is_name(path) { "qcow2" } else { "raw" };
        let read_only = if *read_only { "on" } else { "off" };
        let boots = if *boots { ",bootindex=0" } else { "" };
        command
            .arg("-drive")
            .arg(format!(
                "file={name},if=none,id=disk{i},format={format},readonly={read_only}"
            ))
            .arg("-device")
            .arg(format!(
                "virtio-blk-pci,drive=disk{i},disable-legacy=on{boots}"
            ));
    }
    command
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

/// Programs that others contain, so they get built first.
const EMBEDDED: &[&str] = &[
    "adder",
    "demo",
    "home-demo",
    "disk",
    "display",
    "easton",
    "files",
    "gpu",
    "ipc",
    "keyboard",
    "memory",
    "names",
    "net",
    "netcard",
    "probe",
    "serial",
    "sound",
    "soundcard",
    "terminal",
    "tpm",
    "updates",
];

/// Programs that the kernel can start first.
const FIRST_PROGRAMS: &[&str] = &["init", "tests"];

/// These are only in the images of their own tests, because they're large.
const C_TESTS: &[&str] = &["ctests"];
/// The shell.
const FISH: &[&str] = &["fish"];
/// The desktop that people get: the compositor, its program for the panel and the
/// background, its terminal, the shell, and what asks people where to save something.
const WESTON: &[&str] = &[
    "weston",
    "weston-panel",
    "weston-terminal",
    "fish",
    "picker",
    "ask-permission",
    "give-permission",
    "launcher",
    "accounts",
    "login",
];

/// The compositors that use the driver for the graphics card.
const DESKTOPS: &[&str] = &["weston", "labwc"];

/// The other compositor, with the same terminal and shell.
const LABWC: &[&str] = &[
    "labwc",
    "weston-terminal",
    "picker",
    "ask-permission",
    "give-permission",
    "fish",
    "accounts",
    "login",
];
/// The same for LXQt and KDE, whose own programs are built by [`lxqt`] and [`kde`].
const LXQT: &[&str] = &[
    "labwc",
    "launcher",
    "bus",
    "sessiond",
    "hatpak",
    "picker",
    "portal",
    "ask-permission",
    "give-permission",
    "weston-terminal",
    "fish",
    "accounts",
    "login",
];
/// Without a desktop.
const HOME_TESTS: &[&str] = &["accounts"];
const LABWC_AND_C_TESTS: &[&str] = &["labwc", "ctests"];
const WESTON_AND_C_TESTS: &[&str] = &["weston", "ctests"];
/// What distros can choose from.
const DISTRO: &[&str] = &[
    "weston",
    "weston-panel",
    "weston-terminal",
    "picker",
    "ask-permission",
    "give-permission",
    "labwc",
    "launcher",
    "fish",
    "accounts",
    "login",
];

/// The large programs for what people can start.
fn own_programs(options: &str) -> &'static [&'static str] {
    match options {
        WESTON_OPTIONS => WESTON,
        LABWC_OPTIONS => LABWC,
        CONSOLE_OPTIONS | EASTON_OPTIONS | HEADLESS_OPTIONS => FISH,
        ONE_CONSOLE | ONE_DESKTOP | FRAGILE_DESKTOP | TWO_FISHES | ONE_SERIAL => FISH,
        _ => &[],
    }
}

/// Programs that the shell can start. Beside the source of each is a file that says
/// what it needs.
const PROGRAMS: &[&str] = &[
    "snake",
    "hang",
    "printenv",
    "toybox",
    "ping",
    "sudo",
    "service",
    "permissions",
    "curl",
    "bsdtar",
    "bsdunzip",
    "netsurf",
    "nano",
    "tree",
    "fastfetch",
    "procps",
    "hatpak",
    "gpu-test",
    "weston-simple-egl",
    "user",
    "leave",
    "system",
];

/// Commands that another program does, but with needs of their own.
const COMMANDS: &[(&str, &str)] = &[
    ("toybox", "kill"),
    ("toybox", "wget"),
    ("procps", "pgrep"),
    ("procps", "pkill"),
    ("procps", "ps"),
    ("procps", "top"),
    ("service", "poweroff"),
    ("service", "pstree"),
    ("service", "reboot"),
    ("user", "logout"),
];

const TARGET: &str = "x86_64-unknown-none";

/// Builds the kernel, the user programs, and `more` of them. Each call of Cargo takes a
/// moment, so there are only two.
fn build_guest(blood: bool, more: &[&str]) -> Result<()> {
    let mut programs = [PROGRAMS, EMBEDDED, more].concat();
    if blood {
        blood_library()?;
        programs.push("greeter");
    }
    // Cargo can't build that one with the others.
    let has_fish = programs.contains(&"fish");
    if has_fish {
        programs.retain(|name| *name != "fish");
        programs.push("libc-archive");
    }
    build(&programs)?;
    if has_fish {
        fish::build()?;
    }
    let mut new = [EMBEDDED, more].concat();
    // Those that Cargo just built with the others, so they are there and not from before.
    new.retain(|name| *name != "fish");
    for (list, text) in [
        (
            "user/init/weston.services",
            include_str!("../../user/init/weston.services"),
        ),
        ("xtask/services/lxqt", lxqt::SERVICES),
        ("xtask/services/kde", kde::SERVICES),
    ] {
        check_memory(list, text, &new)?;
    }
    // These have some of the others inside.
    build(&[&["kernel"], FIRST_PROGRAMS].concat())
}

/// Whether each service with one of these programs has the memory to start. Otherwise, a program
/// that grew only shows at boot, and only with that list.
fn check_memory(list: &str, text: &str, programs: &[&str]) -> Result<()> {
    let mut storage = service_list::Storage::new();
    let services = service_list::parse(text, &mut storage)
        .map_err(|problem| format!("{list} has a mistake in {problem}"))?;
    for service in services {
        let Some(program) = service.loaded.filter(|name| programs.contains(name)) else {
            continue;
        };
        let file = fs::read(built(program))?;
        let needed = frames_needed(&file, service).ok_or(format!("{program} isn't a program"))?;
        if service.frames < needed {
            let (name, frames) = (service.name, service.frames);
            return Err(format!(
                "{list}: {name} has {frames} frames, and needs at least {needed} to start"
            )
            .into());
        }
    }
    Ok(())
}

/// What init takes from a service's memory to start it, at least. Nothing if this is no program.
fn frames_needed(file: &[u8], service: &service_list::Service) -> Option<u64> {
    /// The stack, and what `Child::load` in `user/rt` makes for each program.
    const FOR_EACH: u64 = 16 + 23;
    let elf = elf::Elf::parse(file).ok()?;
    let sizes = elf.segments().map(|segment| {
        let pages = segment.pages();
        (pages.end - pages.start).div_ceil(abi::FRAME_SIZE)
    });
    let pages: u64 = sizes.sum();
    let regions = service.extras.iter().map(|extra| match extra {
        service_list::Extra::Memory(frames) => *frames,
        _ => 0,
    });
    Some(pages + pages / 512 + FOR_EACH + regions.sum::<u64>())
}

fn build(packages: &[&str]) -> Result<()> {
    clang::get()?;
    let target = root().join("target");
    check(
        Command::new(env!("CARGO"))
            .current_dir(root())
            .args(["build", "--quiet", "--release", "--target", TARGET])
            .arg("--target-dir")
            .arg(&target)
            .args(packages.iter().flat_map(|name| ["--package", name]))
            .env("MINUX_BLOOD_LIBRARY", target.join(BLOOD_LIBRARY))
            .env("MINUX_PROGRAMS", target.join(TARGET).join("release"))
            .env(
                "CARGO_TARGET_X86_64_UNKNOWN_NONE_RUSTFLAGS",
                "-Crelocation-model=static",
            ),
    )
}

const BLOOD_LIBRARY: &str = "blood/libgreeter.a";

/// Compiles the half of the greeter that is written in Blood.
fn blood_library() -> Result<()> {
    let target = root().join("target");
    let compiler = blood(&target)?;
    let library = target.join(BLOOD_LIBRARY);
    let build = target.join("blood");
    // A copy, so that whatever Blood writes next to its input stays out of the
    // source tree. It keeps its cache in the home directory, like Cargo.
    let sources = build.join("greeter");
    fs::create_dir_all(&sources)?;
    for file in ["package.blood", "main.blood"] {
        fs::copy(
            root().join("user/greeter/blood").join(file),
            sources.join(file),
        )?;
    }
    let blood = |arguments: &[&str]| {
        check(
            Command::new(&compiler)
                .current_dir(&sources)
                .args(arguments)
                // No AVX, which Minux doesn't save when it switches threads.
                .env("BLOOD_CPU", "generic")
                .stdout(Stdio::null()),
        )
    };
    let output = library.display().to_string();
    blood(&[
        "build",
        "--release",
        "--emit",
        "staticlib",
        "--target",
        "x86_64-unknown-linux-musl",
        "--offline",
        "-o",
        &output,
    ])
}

/// The recovery key that the log had when the home was made. It's kept with the TPM, for the
/// second run.
fn recovery_key(iso: &Path) -> Result<Option<String>> {
    let directory = tpm::directory(&iso.with_extension("disk"));
    if !directory.exists() {
        return Ok(None);
    }
    let file = directory.join("recovery-key");
    let log = fs::read(iso.with_extension("log"))?;
    let log = String::from_utf8_lossy(&log);
    if let Some((_, rest)) = log.split_once("the recovery key is ") {
        fs::write(&file, rest.lines().next().unwrap_or_default())?;
    }
    Ok(Some(fs::read_to_string(file)?))
}

/// See [`Step::Secrets`].
fn look_for_secrets(
    monitor: &mut impl Write,
    iso: &Path,
    user: &str,
    password: &str,
    expected: bool,
) -> Result<()> {
    let disk = iso.with_extension("disk");
    let key = match recovery_key(iso)? {
        Some(recovery) => {
            // It's right, but the disk is of no use without the TPM.
            if disk::home_key(&disk, user, password).is_ok() {
                return Err("the password opens the home without the TPM".into());
            }
            disk::home_key(&disk, user, &recovery)?
        }
        None => disk::home_key(&disk, user, password)?,
    };
    let path = iso.with_extension("memory");
    let size: u64 = 1 << 30;
    fs::write(&path, "")?;
    writeln!(monitor, "pmemsave 0 {size} \"{}\"", path.display())?;
    let mut tries = 0;
    while fs::metadata(&path)?.len() < size {
        tries += 1;
        if tries == 1000 {
            return Err("QEMU didn't save the computer's memory".into());
        }
        thread::sleep(Duration::from_millis(20));
    }
    let memory = fs::read(&path)?;
    fs::remove_file(path)?;
    let key = disk::find_parts(&memory, &*key);
    let words: Vec<_> = memchr::memmem::find_iter(&memory, password.as_bytes()).collect();
    match expected {
        true if key.is_empty() => Err("the key isn't in the memory, so this looks wrong".into()),
        false if !key.is_empty() => {
            Err(format!("the key is still in the memory, at {key:#x?}").into())
        }
        false if !words.is_empty() => {
            Err(format!("the password is still in the memory, at {words:#x?}").into())
        }
        _ => Ok(()),
    }
}

impl Step {
    /// `running` says whether there is still time.
    fn run(
        &self,
        monitor: &mut impl Write,
        iso: &Path,
        log: &Path,
        serial: &mut Option<UnixStream>,
        mut running: impl FnMut() -> bool,
    ) -> Result<()> {
        let mut last = String::new();
        let mut looked = false;
        while running() {
            looked = true;
            let done = match *self {
                Log(text) => fs::read(log)
                    .is_ok_and(|output| String::from_utf8_lossy(&output).contains(text)),
                Keys(keys) => {
                    for key in keys.split(' ') {
                        writeln!(monitor, "sendkey {key}")?;
                        // QEMU holds each key for 100 ms, and the keyboard's own
                        // memory is small.
                        thread::sleep(Duration::from_millis(120));
                    }
                    true
                }
                Screen(text) => {
                    last = Picture::take(monitor, iso)?.text(0, 0, &OWN_FONT);
                    last.contains(text)
                }
                Window(left, top, text) => {
                    last = Picture::take(monitor, iso)?.text(left, top, &OWN_FONT);
                    last.contains(text)
                }
                Terminal(left, top, text) => {
                    last = Picture::take(monitor, iso)?.text(left, top, &TERMINAL_FONT);
                    last.contains(text)
                }
                Konsole(left, top, text) => {
                    last = Picture::take(monitor, iso)?.text(left, top, &KONSOLE_FONT);
                    last.contains(text)
                }
                // QEMU may not be there yet.
                Attach => attach(serial, iso).is_ok(),
                Type(text) => {
                    attach(serial, iso)?.write_all(text.as_bytes())?;
                    true
                }
                Serial(text) => {
                    last = String::from_utf8_lossy(&fs::read(iso.with_extension("second.log"))?)
                        .into_owned();
                    last.contains(text)
                }
                SerialAfter(first, text) => {
                    last = String::from_utf8_lossy(&fs::read(iso.with_extension("second.log"))?)
                        .into_owned();
                    let mut parts = last.rsplitn(2, first);
                    parts.next().is_some_and(|rest| rest.contains(text)) && parts.next().is_some()
                }
                Move(mut x, mut y) => {
                    // A mouse can't report more at once.
                    while (x, y) != (0, 0) {
                        let (right, down) = (x.clamp(-120, 120), y.clamp(-120, 120));
                        writeln!(monitor, "mouse_move {right} {down}")?;
                        thread::sleep(Duration::from_millis(40));
                        (x, y) = (x - right, y - down);
                    }
                    true
                }
                Shake(times) => {
                    for i in 0..times {
                        let way = if i / 4 % 2 == 0 { 1 } else { -1 };
                        writeln!(monitor, "mouse_move {} {}", way * 60, way * 25)?;
                        // Any moment could be the one in which it's drawing.
                        thread::sleep(Duration::from_millis(i as u64 * 7 % 30));
                        let picture = Picture::take(monitor, iso)?;
                        if !picture.is_one_window() {
                            return Err(format!("picture {i} shows a torn window").into());
                        }
                    }
                    true
                }
                Wheel(clicks) => {
                    for _ in 0..clicks.abs() {
                        // QEMU says it the other way round.
                        writeln!(monitor, "mouse_move 0 0 {}", -clicks.signum())?;
                        thread::sleep(Duration::from_millis(40));
                    }
                    true
                }
                Wiggle(times) => {
                    for i in 0..times {
                        let way = if i / 4 % 2 == 0 { -1 } else { 1 };
                        writeln!(monitor, "mouse_move {} {}", way * 60, way * 45)?;
                        thread::sleep(Duration::from_millis(5));
                    }
                    true
                }
                Point(x, y) => {
                    point(iso, iter::once((x, y)))?;
                    thread::sleep(Duration::from_millis(40));
                    true
                }
                Follow(most) => {
                    let time = follow(monitor, iso)?;
                    println!("{:?}: the mouse took {time} ms", iso.file_stem());
                    if time > most {
                        return Err(format!("the mouse took {time} ms, not {most}").into());
                    }
                    true
                }
                Button(down) | RightButton(down) => {
                    let button = if matches!(self, Button(_)) { 1 } else { 2 };
                    writeln!(monitor, "mouse_button {}", u8::from(down) * button)?;
                    thread::sleep(Duration::from_millis(40));
                    true
                }
                Pause(milliseconds) => {
                    thread::sleep(Duration::from_millis(milliseconds));
                    true
                }
                Resize(width, height) => {
                    resize(iso, width, height)?;
                    true
                }
                Size(width, height) => {
                    let picture = Picture::take(monitor, iso)?;
                    last = format!("{} by {}", picture.width, picture.height);
                    (picture.width, picture.height) == (width, height)
                }
                Secrets(user, password, expected) => {
                    look_for_secrets(monitor, iso, user, password, expected)?;
                    true
                }
                PowerButton => {
                    writeln!(monitor, "system_powerdown")?;
                    true
                }
                Reset => {
                    writeln!(monitor, "system_reset")?;
                    true
                }
                Quit => {
                    writeln!(monitor, "quit")?;
                    true
                }
                Pixel(x, y, color) => {
                    let got = Picture::take(monitor, iso)?.pixel(x, y);
                    last = format!("{got:#08x}");
                    got == color
                }
                Colors(count) => {
                    let picture = Picture::take(monitor, iso)?;
                    let got = picture.pixels.chunks(3).collect::<BTreeSet<_>>().len();
                    last = got.to_string();
                    got >= count
                }
            };
            if done {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(50));
        }
        Err(match self {
            _ if !looked => format!("no time left for {self:?}"),
            Log(text) => format!("the log never said {text:?}"),
            Keys(keys) => format!("ended before pressing {keys:?}"),
            Attach => "ended before the terminal was there".into(),
            Type(text) => format!("ended before typing {text:?}"),
            Serial(text) | SerialAfter(_, text) => {
                format!("the serial port never said {text:?}, but:\n{last}\n")
            }
            Pause(_) => "ended during a pause".into(),
            Resize(..) => "ended before the window got another size".into(),
            Size(width, height) => format!("the screen never was {width} by {height}, but {last}"),
            Secrets(..) => "ended before looking at the memory".into(),
            Reset => "ended before the reset".into(),
            PowerButton => "ended before someone pressed the power button".into(),
            Quit => "ended by itself".into(),
            Move(..) | Point(..) | Button(_) | RightButton(_) | Follow(_) | Shake(_) | Wheel(_)
            | Wiggle(_) => "ended before using the mouse".into(),
            Screen(text) | Window(_, _, text) | Terminal(_, _, text) | Konsole(_, _, text) => {
                format!("the screen never showed {text:?}, but:\n{last}\n")
            }
            Pixel(x, y, color) => {
                format!("pixel {x}, {y} was never {color:#08x}, but {last}")
            }
            Colors(count) => format!("the screen never had {count} colors, but {last}"),
        }
        .into())
    }
}

/// What characters look like, from the space to `~`.
struct Font {
    width: usize,
    height: usize,
    /// One byte per line of a character, or two if it's wider than 8. The first pixel is
    /// the highest bit.
    glyphs: &'static [u8],
    cursor: &'static [u8],
    /// How much blue a pixel of a character has at least.
    darkest: u32,
}

/// The display driver's, which our own windows use as well.
const OWN_FONT: Font = Font {
    width: 8,
    height: 16,
    glyphs: include_bytes!("../../user/rt/font/ter-u16n.psf")
        .split_at(32 + 16)
        .1,
    cursor: &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff],
    darkest: 1,
};

/// JetBrains Mono, as Weston's terminal shows it. The file comes from a picture of all
/// characters there, with the edges that FreeType smooths out made black or white.
const TERMINAL_FONT: Font = Font {
    width: 9,
    height: 20,
    glyphs: include_bytes!("weston-terminal-font.bin"),
    cursor: &[
        0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff,
        0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80,
        0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80,
    ],
    // Just above that of green text, which would only half be there.
    darkest: 0x5a,
};

/// The same font in Konsole, where Qt draws it a little differently.
const KONSOLE_FONT: Font = Font {
    glyphs: include_bytes!("konsole-font.bin"),
    // It starts one row lower than the letters.
    cursor: &[
        0, 0, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80,
        0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff,
        0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80, 0xff, 0x80,
    ],
    ..TERMINAL_FONT
};

/// Connects to the second serial port, unless that's done. The port stops when nobody takes
/// its output, so this does. It also says what kind of terminal this is, if a program asks.
fn attach<'a>(serial: &'a mut Option<UnixStream>, iso: &Path) -> Result<&'a mut UnixStream> {
    const QUESTION: &[u8] = b"\x1b[0c";
    const ANSWER: &[u8] = b"\x1b[?62;22c";
    if serial.is_none() {
        let stream = UnixStream::connect(serial_socket(iso))?;
        let mut terminal = stream.try_clone()?;
        thread::spawn(move || {
            let mut seen = 0;
            let mut buffer = [0; 1024];
            while let Ok(count @ 1..) = terminal.read(&mut buffer) {
                for byte in &buffer[..count] {
                    seen = match *byte == QUESTION[seen] {
                        true => seen + 1,
                        false => usize::from(*byte == QUESTION[0]),
                    };
                    if seen == QUESTION.len() {
                        seen = 0;
                        // The test may be over.
                        let _ = terminal.write_all(ANSWER);
                    }
                }
            }
        });
        *serial = Some(stream);
    }
    Ok(serial.as_mut().expect("it's there now"))
}

/// What the screen shows.
struct Picture {
    width: usize,
    height: usize,
    /// Three bytes each: red, green and blue.
    pixels: Vec<u8>,
}

impl Picture {
    fn take(monitor: &mut impl Write, iso: &Path) -> Result<Self> {
        let path = iso.with_extension("ppm");
        if path.exists() {
            fs::remove_file(&path)?;
        }
        writeln!(monitor, "screendump {}", path.display())?;
        for _ in 0..500 {
            if let Some(picture) = fs::read(&path).ok().and_then(Self::parse) {
                return Ok(picture);
            }
            thread::sleep(Duration::from_millis(10));
        }
        Err("QEMU took no picture of the screen".into())
    }

    /// Reads a PPM file, unless QEMU hasn't written all of it.
    fn parse(mut file: Vec<u8>) -> Option<Self> {
        let mut header = file.splitn(4, |b| *b == b'\n');
        let (magic, size) = (header.next()?, header.next()?);
        let (depth, pixels) = (header.next()?, header.next()?);
        let (width, height) = str::from_utf8(size).ok()?.split_once(' ')?;
        let (width, height) = (width.parse().ok()?, height.parse().ok()?);
        if magic != b"P6" || depth != b"255" || pixels.len() != width * height * 3 {
            return None;
        }
        let pixels = file.split_off(file.len() - pixels.len());
        Some(Self {
            width,
            height,
            pixels,
        })
    }

    /// Whether there is a single rectangle on the background. The mouse must be
    /// inside.
    fn is_one_window(&self) -> bool {
        const BACKGROUND: u32 = 0x2b_3a_4a;
        let mut edges = (0..self.height).filter_map(|y| {
            let is_window = |x: &usize| self.pixel(*x, y) != BACKGROUND;
            let left = (0..self.width).find(is_window)?;
            let right = (0..self.width).rev().find(is_window)?;
            Some((left, right, y))
        });
        let Some((left, right, top)) = edges.next() else {
            return false;
        };
        let same = |(i, edge)| edge == (left, right, top + 1 + i);
        let rows: Vec<_> = edges.enumerate().collect();
        rows.len() + 1 == SHELL_HEIGHT && rows.into_iter().all(same)
    }

    /// The color there. Next to the picture it's none, because the screen may still have
    /// its first, smaller size.
    fn pixel(&self, x: usize, y: usize) -> u32 {
        let start = (y * self.width + x) * 3;
        match self.pixels.get(start..start + 3) {
            Some(color) if x < self.width => {
                color.iter().fold(0, |all, c| all << 8 | u32::from(*c))
            }
            _ => u32::MAX,
        }
    }

    /// The text on it from some place on, without spaces at the end of lines. Anything that isn't a
    /// character of the font becomes `\u{fffd}`. The cursor becomes `_`.
    fn text(&self, left: usize, top: usize, font: &Font) -> String {
        let (width, height) = (font.width, font.height);
        let bytes = width.div_ceil(8);
        let mut glyphs = HashMap::from([(font.cursor, '_')]);
        for (glyph, character) in font.glyphs.chunks(height * bytes).zip(' '..='~') {
            // If two look the same, the first one counts.
            glyphs.entry(glyph).or_insert(character);
        }
        let cell = |column: usize, row: usize| {
            let color = |x, y| self.pixel(left + column * width + x, top + row * height + y);
            let line = |y| {
                let bits = (0..width).fold(0, |bits: u16, x| {
                    bits | u16::from(color(x, y) & 0xff >= font.darkest) << (15 - x)
                });
                bits.to_be_bytes().into_iter().take(bytes)
            };
            let bits: Vec<u8> = (0..height).flat_map(line).collect();
            // A cursor has one color. The background is as bright, but it has a pattern.
            if bits == font.cursor
                && font.cursor[0] != 0
                && (0..width * height).any(|i| color(i % width, i / width) != color(0, 0))
            {
                return '\u{fffd}';
            }
            *glyphs.get(&bits[..]).unwrap_or(&'\u{fffd}')
        };
        let lines = (0..(self.height - top) / height).map(|row| {
            let line: String = (0..(self.width - left) / width)
                .map(|column| cell(column, row))
                .collect();
            // What isn't text can be next to a window.
            line.trim_end_matches(['\u{fffd}', ' ']).to_owned() + "\n"
        });
        lines.collect()
    }
}

/// The files that Minux starts with, under the name that init looks for.
use system_core::FILES;

/// Directories that start out empty, which Git doesn't keep.
const EMPTY: [&str; 5] = ["var/log", "var/tmp", "var/home", "var/lib", "var/lib/homes"];

/// Packs files for the file service.
fn files_archive(entries: &[Entry]) -> Result<Vec<u8>> {
    Ok(system_image::archive::pack(entries, |contents| {
        Some(contents)
    })?)
}

/// What `/etc` and `/var` start with. The certificate is one more that the system trusts.
fn first_files(trusted: Option<&str>) -> Result<Vec<Entry>> {
    let directory = |path: &str| Entry {
        path: path.to_owned(),
        contents: None,
    };
    let mut all: Vec<_> = EMPTY.iter().map(|path| directory(path)).collect();
    let mut image = entries(&root().join("image"))?;
    image.retain(|entry| entry.path != "usr" && !entry.path.starts_with("usr/"));
    all.extend(image);
    if let Some(certificate) = trusted {
        all.push(directory("etc/certificates"));
        all.push(Entry {
            path: "etc/certificates/test.pem".to_owned(),
            contents: Some(certificate.into()),
        });
        let remotes = &hatpak_core::DEFAULTS[1..];
        for entry in all.iter_mut().filter(|entry| entry.path == remotes) {
            entry.contents = Some(hatpak::first_remotes_for_tests().into());
        }
        // Ours isn't on the fake internet.
        let first = &hatpak_core::FIRST[1..];
        for entry in all.iter_mut().filter(|entry| entry.path == first) {
            entry.contents = Some("start skip\n".into());
        }
    }
    Ok(all)
}

/// The disk with `/usr` for the tests that start from a CD, and the list of what is in
/// there.
fn system_disk() -> PathBuf {
    root().join("target/images/system.img")
}

/// The list of what is in `/usr`, under the name that init looks for.
use system_core::LIST as USR_LIST;

/// The image's own service list, under the name that init looks for.
const SERVICES: &str = "services";

fn make_system_disk() -> Result<()> {
    let disk = system_disk();
    fs::create_dir_all(disk.parent().expect("it's in a directory"))?;
    let list = disk::create_system(&disk, &usr()?)?;
    fs::write(disk.with_file_name(USR_LIST), list)?;
    Ok(())
}

/// Everything in a directory, in an order that is always the same.
fn entries(source: &Path) -> Result<Vec<Entry>> {
    let mut all = Vec::new();
    let mut directories = vec![source.to_owned()];
    while let Some(directory) = directories.pop() {
        let entries = fs::read_dir(directory)?.collect::<std::io::Result<Vec<_>>>()?;
        let mut paths: Vec<_> = entries.iter().map(fs::DirEntry::path).collect();
        paths.sort();
        for path in paths {
            let name = path.strip_prefix(source)?.to_str();
            let name = name.ok_or("a file's name isn't UTF-8")?.to_owned();
            let contents = match path.is_dir() {
                true => {
                    directories.push(path);
                    None
                }
                false => Some(fs::read(&path)?),
            };
            all.push(Entry {
                path: name,
                contents,
            });
        }
    }
    Ok(all)
}

/// KDE's desktop and its list of services, without what an older finished build doesn't have.
fn kde_parts() -> Result<(lxqt::Parts, String)> {
    let mut parts = kde::parts().map_err(|why| format!("KDE's files can't be packed: {why}"))?;
    let Some(mut missing) = prebuilt::missing() else {
        return Ok((parts, kde::SERVICES.to_owned()));
    };
    // Not Minux's own services.
    let all: Vec<_> = parts.programs.iter().chain(&parts.others).collect();
    missing.keep_only(&all.iter().map(|(name, _)| *name).collect::<Vec<_>>());
    let mut names = Vec::new();
    for programs in [&mut parts.programs, &mut parts.others] {
        programs.retain(|(name, _)| {
            let is_there = !missing.has(name);
            if !is_there {
                names.push(*name);
            }
            is_there
        });
    }
    if !names.is_empty() {
        println!(
            "Without {}, which that build doesn't have yet.",
            names.join(", ")
        );
    }
    parts.usr.retain(|entry| {
        let name = entry.path.strip_prefix("share/needs/");
        let name = name.and_then(|name| name.strip_suffix(".needs"));
        let needs = entry
            .contents
            .as_deref()
            .and_then(|text| str::from_utf8(text).ok());
        let is_gone = name
            .zip(needs)
            .is_some_and(|(name, needs)| missing.has(prebuilt::program_of(name, needs)));
        !is_gone && !missing.files.contains(&entry.path.as_str())
    });
    let services = missing.leave_out(kde::SERVICES)?;
    Ok((parts, services))
}

/// Adds a version to the disk of this name, or makes the disk. Returns its path and how
/// many versions are on it.
fn install(name: &str, version: versions::Offer, more_settings: &str) -> Result<(PathBuf, usize)> {
    let target = root().join("target");
    let images = target.join("images");
    fs::create_dir_all(&images)?;
    let disk = images.join(format!("{name}.img"));
    let count = versions::install(&disk, version, &limine(&target)?, more_settings)?;
    Ok((disk, count))
}

fn new_version(options: &str, distro: Distro, title: &str) -> Result<versions::Offer> {
    // More options for the kernel, such as `lock-times`.
    let more = env::var("MINUX_OPTIONS").unwrap_or_default();
    let options = format!("{options} {more}");
    let options = options.trim();
    let files = system_image::distro::version_files(
        distro.boot,
        files_archive(&distro.rest)?,
        // The version makes its own.
        Vec::new(),
        distro.key.map(Vec::from),
        distro.image.map(String::into_bytes),
    );
    versions::Offer::new(title, options, files, distro.usr)
}

/// Adds the files that aren't there yet.
fn add_missing(all: &mut Vec<Entry>, more: &[Entry]) {
    for entry in more {
        if all.iter().all(|other| other.path != entry.path) {
            all.push(entry.clone());
        }
    }
}

/// Everything that is part of Minux itself. The bootloader is slow, so it only loads what works
/// without files, and fish for when they don't. Init gets the other programs from `/usr`.
fn system(own: &[&str], mut usr: Vec<Entry>, trusted: Option<&str>) -> Result<Distro> {
    let (early, services): (Vec<_>, Vec<_>) = own.iter().partition(|name| **name == "fish");
    usr.push(Entry {
        path: "libexec".to_owned(),
        contents: None,
    });
    for (name, path) in loaded(&services) {
        usr.push(Entry {
            path: format!("libexec/{name}"),
            contents: Some(fs::read(path)?),
        });
    }
    let mut boot = Vec::new();
    let first = iter::once(&"kernel").chain(FIRST_PROGRAMS);
    let first = first.map(|name| (name.to_string(), built(name)));
    for (name, path) in first.chain(loaded(&early)) {
        boot.push((name, fs::read(path)?));
    }
    Ok(Distro {
        mode: "weston".to_owned(),
        key: None,
        signature: None,
        image: None,
        boot,
        usr,
        rest: first_files(trusted)?,
    })
}

/// Where a program is after it was built.
fn built(name: &str) -> PathBuf {
    let target = root().join("target").join(TARGET);
    target.join("release").join(name)
}

/// The names and paths of the large programs that init starts.
fn loaded(own: &[&str]) -> Vec<(String, PathBuf)> {
    let all = own.iter();
    all.map(|name| ((*name).to_owned(), built(name))).collect()
}

/// The files of `/usr`: those of `image/usr`, the programs in `bin`, and what each of
/// them needs in `share/needs`.
fn usr() -> Result<Vec<Entry>> {
    let mut all = entries(&root().join("image/usr"))?;
    let mut add = |path: String, contents: Option<Vec<u8>>| {
        // Something else may have made the directory.
        if contents.is_some() || all.iter().all(|entry| entry.path != path) {
            all.push(Entry { path, contents });
        }
    };
    for directory in ["bin", "share", "share/needs", "share/backgrounds"] {
        add(directory.to_owned(), None);
    }
    let user = root().join("user");
    for name in PROGRAMS.iter().copied() {
        let program = fs::read(built(name))?;
        let needs = fs::read_to_string(user.join(name).join(format!("{name}.needs")))?;
        let parsed = Needs::parse(&needs);
        let parsed = parsed.map_err(|line| format!("{name}.needs: line {line} makes no sense"))?;
        // The disk keeps the same contents only once.
        let mut names: Vec<_> = parsed
            .commands()
            .map(|name| (name, needs.clone()))
            .collect();
        names.push((name, needs.clone()));
        for (_, command) in COMMANDS.iter().filter(|(program, _)| *program == name) {
            let needs = user.join(name).join(format!("{command}.needs"));
            names.push((command, fs::read_to_string(needs)?));
        }
        for (name, needs) in names {
            add(format!("bin/{name}"), Some(program.clone()));
            add(format!("share/needs/{name}.needs"), Some(needs.into()));
        }
    }
    // Fish takes these before its own.
    add("share/fish/vendor_completions.d".to_owned(), None);
    for (name, text) in commands::completions::all() {
        let path = format!("share/fish/vendor_completions.d/{name}.fish");
        add(path, Some(text.into()));
    }
    Ok(all)
}

/// Puts what the bootloader loads for Minux into the `boot` directory of an image. Returns
/// the names of the files after the kernel, in the order that init expects.
fn boot_files(name: &str, own: &[&str], trusted: Option<&str>, list: &str) -> Result<Vec<String>> {
    let boot = root().join("target/images").join(name).join("boot");
    fs::create_dir_all(&boot)?;
    let mut modules = Vec::new();
    for name in ["kernel"].iter().chain(FIRST_PROGRAMS) {
        fs::copy(built(name), boot.join(name))?;
    }
    modules.extend(FIRST_PROGRAMS.iter().map(|name| name.to_string()));
    fs::write(boot.join(FILES), files_archive(&first_files(trusted)?)?)?;
    modules.push(FILES.to_owned());
    fs::write(boot.join(USR_LIST), list)?;
    modules.push(USR_LIST.to_owned());
    for (name, path) in loaded(own) {
        fs::copy(path, boot.join(&name))?;
        modules.push(name);
    }
    Ok(modules)
}

/// Packs the built kernel into a bootable ISO. It can trust one more certificate.
fn image(name: &str, test: &Test, trusted: Option<&str>) -> Result<PathBuf> {
    let list = fs::read_to_string(system_disk().with_file_name(USR_LIST))?;
    let mut modules = boot_files(name, test.own_programs(), trusted, &list)?;
    let target = root().join("target");
    if let Some(services) = test.services {
        fs::write(
            target.join("images").join(name).join("boot").join(SERVICES),
            services,
        )?;
        modules.push(SERVICES.to_owned());
    }
    let limine = limine(&target)?;
    let files = target.join("images").join(name);
    for file in ["limine-bios.sys", "limine-bios-cd.bin"] {
        fs::copy(limine.join(file), files.join("boot").join(file))?;
    }
    let names: Vec<_> = iter::once("kernel")
        .chain(modules.iter().map(String::as_str))
        .map(|name| (name, None))
        .collect();
    let entry = versions::entry("Minux", "boot", test.options, &names);
    fs::write(
        files.join("boot/limine.conf"),
        format!("timeout: 0\n\n{entry}"),
    )?;

    let iso = target.join("images").join(format!("{name}.iso"));
    let log = fs::File::create(iso.with_extension("xorriso.log"))?;
    check(
        Command::new("xorriso")
            .args([
                "-report_about",
                "WARNING",
                "-as",
                "mkisofs",
                "-quiet",
                "-R",
                "-J",
            ])
            .args(["-b", "boot/limine-bios-cd.bin", "-no-emul-boot"])
            .args(["-boot-load-size", "4", "-boot-info-table"])
            .arg(&files)
            .arg("-o")
            .arg(&iso)
            // It prints a version banner to stderr even when it succeeds.
            .stderr(log),
    )?;
    Ok(iso)
}

/// Downloads the pinned Limine release once and returns its directory.
fn limine(target: &Path) -> Result<PathBuf> {
    let dir = download(
        &target.join(format!("limine-{LIMINE_VERSION}")),
        &format!(
            "https://github.com/Limine-Bootloader/Limine/releases/download/v{LIMINE_VERSION}/limine-binary.tar.gz"
        ),
        LIMINE_SHA256,
    )?;
    Ok(dir.join("limine-binary"))
}

/// Downloads the pinned Blood release once and returns the compiler's path.
fn blood(target: &Path) -> Result<PathBuf> {
    if !cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        return Err("building the Blood service needs x86-64 Linux".into());
    }
    let dir = target.join(format!("blood-{BLOOD_VERSION}"));
    if !dir.exists() {
        println!("Downloading Blood {BLOOD_VERSION}, about 140 MB");
    }
    let dir = download(
        &dir,
        &format!(
            "https://github.com/anomalyco/blood/releases/download/v{BLOOD_VERSION}/blood-{BLOOD_VERSION}-linux-x86_64.tar.gz"
        ),
        BLOOD_SHA256,
    )?;
    Ok(dir.join("blood"))
}

/// Downloads and unpacks an archive into `dir`, unless that's already done.
fn download(dir: &Path, url: &str, sha256: &str) -> Result<PathBuf> {
    // Several unit tests may want the same one at once.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let done = dir.join("verified");
    if done.exists() {
        return Ok(dir.into());
    }
    fs::create_dir_all(dir)?;
    let archive = dir.join("archive");
    check(
        Command::new("curl")
            .args(["-fsSL", "--retry", "5", "--connect-timeout", "20"])
            // Some servers stop in the middle and say nothing.
            .args(["--speed-time", "20", "--speed-limit", "1000", "-o"])
            .arg(&archive)
            .arg(url),
    )?;
    let hash = format!("{:x}", Sha256::digest(fs::read(&archive)?));
    if hash != sha256 {
        return Err(format!("{url} has SHA-256 {hash}, expected {sha256}").into());
    }
    // Python packages are those too.
    if url.ends_with(".zip") || url.ends_with(".whl") {
        ZipArchive::new(fs::File::open(&archive)?)?.extract(dir)?;
    } else if url.ends_with(".ttf") {
        fs::copy(&archive, dir.join("font.ttf"))?;
    } else {
        check(
            Command::new("tar")
                .arg("-xf")
                .arg(&archive)
                .arg("-C")
                .arg(dir),
        )?;
    }
    prebuilt::keep(&archive, url, sha256)?;
    fs::remove_file(archive)?;
    fs::write(done, "")?;
    Ok(dir.into())
}

fn check(command: &mut Command) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    let status = command.status().map_err(|e| format!("{program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} failed: {status}").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_crashes() {
        let fine = "init: restarting compositor: a user logged in\ninit: started plasmashell\n\
            init: ksplash finished: Exited(0)\n";
        assert!(crashes(fine).is_empty());
        let bad = "init: restarting plasmashell: Crashed\n";
        assert_eq!(crashes(&format!("{fine}{bad}")), [bad.trim()]);
        assert_eq!(crashes("init: giving up on files: Crashed\n").len(), 1);
        assert_eq!(crashes("init: ps2 finished: Exited(1)\n").len(), 1);
    }

    /// Minux makes this archive itself for a downloaded system, and a signature is only right
    /// for exactly the same bytes.
    #[test]
    fn packs_files_like_others() {
        let mut entries = first_files(Some("some certificate")).unwrap();
        let long = format!("var/{}/{}", "a".repeat(90), "b".repeat(90));
        entries.push(Entry {
            path: long,
            contents: Some(vec![7; 1000]),
        });
        let mut archive = tar::Builder::new(Vec::new());
        for Entry { path, contents } in &entries {
            let (kind, mode) = match contents {
                None => (tar::EntryType::Directory, 0o755),
                Some(_) => (tar::EntryType::Regular, 0o644),
            };
            let contents = contents.as_deref().unwrap_or_default();
            let mut header = tar::Header::new_ustar();
            header.set_entry_type(kind);
            header.set_size(contents.len() as u64);
            header.set_mode(mode);
            archive.append_data(&mut header, path, contents).unwrap();
        }
        assert!(archive.into_inner().unwrap() == files_archive(&entries).unwrap());
    }
}
