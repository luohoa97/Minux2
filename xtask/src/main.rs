//! Host-side build, image, run and test commands. See the README.

use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const LIMINE_VERSION: &str = "12.12.0";
const LIMINE_SHA256: &str = "c79f417dbda8f431c6907f1306da83205fe4200130d7d5011786d290e860ff40";

const BLOOD_VERSION: &str = "0.0.26";
const BLOOD_SHA256: &str = "48d8559540831112ae35d5699db990eec5176566eee8e3ac29505fd34e62c1e6";

/// Starts the services that show off Blood.
const BLOOD_OPTIONS: &str = "argument=5";

const TEST_TIMEOUT: Duration = Duration::from_secs(30);

/// QEMU's exit codes for the kernel's `qemu::ExitCode` values.
const SUCCESS: i32 = 33;
const FAILURE: i32 = 35;

/// Something a test does through QEMU while Minux runs.
enum Step {
    /// Waits until the serial output contains this.
    Log(&'static str),
    /// Presses keys, by QEMU's names for them.
    Keys(&'static str),
    /// Waits until the screen shows this text.
    Screen(&'static str),
    /// Waits until a pixel has this color.
    Pixel(usize, usize, u32),
}
use Step::{Keys, Log, Pixel, Screen};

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
    };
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
    Test {
        name: "shell",
        options: "exit argument=8",
        output: &["init: shell finished: Exited(0)", "init: all done"],
        steps: &[
            Screen("Type help for a list of commands.\nsh> _"),
            Keys("h e l p ret"),
            Screen("exit          end this shell\nsh> _"),
            Keys("c l e a r ret"),
            // Wrong letters, fixed in the middle and at both ends.
            Keys("x c h o spc h i x home delete e end backspace shift-1"),
            Keys("left left left shift-o shift-h spc ret"),
            Screen("sh> echo OH hi!\nOH hi!\nsh> _"),
            // The draft comes back after a look at the history.
            Keys("e c h o spc 2 up down 3 ret"),
            Screen("sh> echo 23\n23\nsh> _"),
            Keys("up up ret"),
            Screen("23\nsh> echo OH hi!\nOH hi!\nsh> _"),
            Keys("n o ctrl-c n o p e ret"),
            Screen("sh> no^C\nsh> nope\nnope: no such command. Try help\nsh> _"),
            Keys("s t a t u s ret"),
            Screen("Minux has been running for 0 min"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "snake",
        options: "exit argument=8",
        output: &["init: shell finished: Exited(0)", "init: all done"],
        steps: &[
            Screen("sh> _"),
            // With this number, the first food is right above the snake.
            Keys("s n a k e spc 1 2 4 ret"),
            Screen("Score: 0     Best: 0     Arrows or WASD steer"),
            Pixel(657, 310, 0xff_50_50),
            Keys("up"),
            Screen("Score: 1     Best: 1     Game over"),
            // The head is at the top wall.
            Pixel(657, 65, 0x9c_ff_70),
            Keys("ret"),
            Screen("Score: 0     Best: 1     Arrows or WASD steer"),
            Keys("s p"),
            Screen("Paused"),
            // It turns left and hits a wall. When it turns isn't always the same,
            // so it may eat on the way.
            Keys("a"),
            Screen("Game over"),
            Keys("esc"),
            Screen("sh> _"),
            // The memory of the first one must be free again.
            Keys("s n a k e ret"),
            Screen("Arrows or WASD steer"),
            Keys("q"),
            Screen("sh> _"),
            Keys("e x i t ret"),
        ],
        ..Test::DEFAULT
    },
    Test {
        name: "circular-services",
        options: "exit argument=3",
        exit: FAILURE,
        output: &["init: not starting anything: services wait for each other in a circle"],
        ..Test::DEFAULT
    },
];

fn main() -> ExitCode {
    let command = env::args().nth(1);
    let result = match command.as_deref() {
        Some("build") => normal_image(false).map(|iso| println!("{}", iso.display())),
        Some("run") => match env::args().nth(2).as_deref() {
            None => run(false),
            Some("blood") => run(true),
            Some(other) => Err(format!("run doesn't know {other:?}").into()),
        },
        Some("test") => test(env::args().nth(2).as_deref().unwrap_or("")),
        Some("verify") => verify(),
        _ => Err("usage: cargo xtask <build|run [blood]|test [name]|verify>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// An image for people. Blood takes a large download, so it's only in there if
/// they ask.
fn normal_image(blood: bool) -> Result<PathBuf> {
    build_guest(blood)?;
    if blood {
        image("minux-blood", BLOOD_OPTIONS)
    } else {
        image("minux", "")
    }
}

fn can_open_windows() -> bool {
    let set = |name| env::var_os(name).is_some_and(|value| !value.is_empty());
    cfg!(not(target_os = "linux")) || set("DISPLAY") || set("WAYLAND_DISPLAY")
}

fn run(blood: bool) -> Result<()> {
    let iso = normal_image(blood)?;
    let mut qemu = qemu(&iso);
    if can_open_windows() {
        println!("Booting Minux. Close its window to quit.");
    } else {
        println!("Booting Minux without a window. Press Ctrl-A then X to quit.");
        qemu.args(["-display", "none"]);
    }
    // Both serial ports and QEMU's own prompt share the terminal.
    check(
        qemu.args(["-chardev", "stdio,mux=on,signal=off,id=terminal"])
            .args(["-serial", "chardev:terminal", "-serial", "chardev:terminal"])
            .args(["-mon", "chardev=terminal"]),
    )
}

/// Runs the Kani proofs, one per CPU at a time.
fn verify() -> Result<()> {
    check(Command::new("cargo").current_dir(root()).args([
        "kani",
        "--package",
        "kcore",
        "-j",
        "--output-format",
        "terse",
    ]))
}

/// Runs the tests whose name contains `name`.
fn test(name: &str) -> Result<()> {
    let tests: Vec<_> = TESTS.iter().filter(|t| t.name.contains(name)).collect();
    check(Command::new(env!("CARGO")).current_dir(root()).args([
        "test",
        "--quiet",
        "--package",
        "kcore",
        "--package",
        "snake-game",
    ]))?;
    build_guest(true)?;
    let isos = tests
        .iter()
        .map(|test| image(&format!("test-{}", test.name), test.options))
        .collect::<Result<Vec<_>>>()?;
    // Each test is its own single-CPU virtual machine, so they run in parallel.
    let results: Vec<Result<()>> = thread::scope(|scope| {
        let running: Vec<_> = tests
            .iter()
            .zip(&isos)
            .map(|(test, iso)| scope.spawn(|| run_test(test, iso)))
            .collect();
        running
            .into_iter()
            .map(|thread| thread.join().expect("test thread panicked"))
            .collect()
    });
    let mut failed = 0;
    for (test, result) in tests.iter().zip(results) {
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

fn run_test(test: &Test, iso: &Path) -> Result<()> {
    let log = iso.with_extension("log");
    let second_log = iso.with_extension("second.log");
    let mut qemu = qemu(iso)
        .args(["-display", "none"])
        .arg("-serial")
        .arg(format!("file:{}", log.display()))
        .arg("-serial")
        .arg(format!("file:{}", second_log.display()))
        .args(["-monitor", "stdio"])
        .args(["-device", "isa-debug-exit,iobase=0xf4,iosize=0x04"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .map_err(|e| format!("qemu-system-x86_64: {e}"))?;
    let end = Instant::now() + TEST_TIMEOUT;

    let mut monitor = qemu.stdin.take().expect("it's a pipe");
    let steps = test.steps.iter().try_for_each(|step| {
        // Ends early if QEMU does.
        step.run(&mut monitor, iso, &log, || {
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

    let output = String::from_utf8_lossy(&fs::read(&log)?).into_owned();
    steps.map_err(|error| format!("{error}, serial output:\n{output}"))?;
    let Some(status) = status else {
        return Err(format!("timed out, serial output:\n{output}").into());
    };
    if status.code() != Some(test.exit) {
        return Err(format!("{status}, expected {}, serial output:\n{output}", test.exit).into());
    }
    contains_in_order(&output, test.output)?;
    let second = String::from_utf8_lossy(&fs::read(&second_log)?).into_owned();
    contains_in_order(&second, test.second_output)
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

fn qemu(iso: &Path) -> Command {
    let mut command = Command::new("qemu-system-x86_64");
    command
        .args([
            "-machine",
            "q35",
            "-cpu",
            "qemu64,+smep,+smap",
            "-smp",
            "1",
            "-m",
            "128M",
        ])
        .args(["-no-reboot", "-net", "none", "-cdrom"])
        .arg(iso);
    command
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

/// Programs that others contain, so they get built first.
const EMBEDDED: &[&str] = &[
    "adder", "demo", "display", "ipc", "keyboard", "names", "probe", "serial", "shell",
];

/// Programs that the kernel can start first.
const FIRST_PROGRAMS: &[&str] = &["init", "tests"];

const TARGET: &str = "x86_64-unknown-none";

/// Builds the kernel and the user programs.
fn build_guest(blood: bool) -> Result<()> {
    // The shell includes it.
    build(&["snake"])?;
    build(EMBEDDED)?;
    if blood {
        blood_library()?;
        build(&["greeter"])?;
    }
    build(&[&["kernel"], FIRST_PROGRAMS].concat())
}

fn build(packages: &[&str]) -> Result<()> {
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

impl Step {
    /// `running` says whether there is still time.
    fn run(
        &self,
        monitor: &mut impl Write,
        iso: &Path,
        log: &Path,
        mut running: impl FnMut() -> bool,
    ) -> Result<()> {
        let mut last = String::new();
        while running() {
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
                    last = Picture::take(monitor, iso)?.text();
                    last.contains(text)
                }
                Pixel(x, y, color) => {
                    let got = Picture::take(monitor, iso)?.pixel(x, y);
                    last = format!("{got:#08x}");
                    got == color
                }
            };
            if done {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(50));
        }
        Err(match self {
            Log(text) => format!("the log never said {text:?}"),
            Keys(keys) => format!("ended before pressing {keys:?}"),
            Screen(text) => format!("the screen never showed {text:?}, but:\n{last}\n"),
            Pixel(x, y, color) => {
                format!("pixel {x}, {y} was never {color:#08x}, but {last}")
            }
        }
        .into())
    }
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

    fn pixel(&self, x: usize, y: usize) -> u32 {
        let start = (y * self.width + x) * 3;
        let color = &self.pixels[start..start + 3];
        color.iter().fold(0, |all, c| all << 8 | u32::from(*c))
    }

    /// The text on it, without spaces at the end of lines. Anything that isn't a
    /// character of the display's font becomes `\u{fffd}`. The cursor becomes `_`.
    fn text(&self) -> String {
        const FONT: &[u8] = include_bytes!("../../user/display/font/ter-u16n.psf");
        // The same layout that the display driver relies on.
        let glyphs = FONT[32 + 16..].chunks(16).zip(' '..='~');
        const CURSOR: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0xff, 0xff];
        let glyphs: HashMap<&[u8], char> = glyphs.chain([(CURSOR, '_')]).collect();
        let cell = |column: usize, row: usize| {
            let line = |y| {
                (0..8).fold(0, |bits: u8, x| {
                    let on = self.pixel(column * 8 + x, row * 16 + y) != 0;
                    bits << 1 | u8::from(on)
                })
            };
            let bits: [u8; 16] = std::array::from_fn(line);
            *glyphs.get(&bits[..]).unwrap_or(&'\u{fffd}')
        };
        let lines = (0..self.height / 16).map(|row| {
            let line: String = (0..self.width / 8)
                .map(|column| cell(column, row))
                .collect();
            line.trim_end().to_owned() + "\n"
        });
        lines.collect()
    }
}

/// Packs the built kernel into a bootable ISO.
fn image(name: &str, options: &str) -> Result<PathBuf> {
    let target = root().join("target");
    let limine = limine(&target)?;
    let files = target.join("images").join(name);
    fs::create_dir_all(files.join("boot"))?;
    for name in ["kernel"].iter().chain(FIRST_PROGRAMS) {
        fs::copy(
            target.join(TARGET).join("release").join(name),
            files.join("boot").join(name),
        )?;
    }
    for file in ["limine-bios.sys", "limine-bios-cd.bin"] {
        fs::copy(limine.join(file), files.join("boot").join(file))?;
    }
    let modules: String = FIRST_PROGRAMS
        .iter()
        .map(|name| format!("    module_path: boot():/boot/{name}\n    module_string: {name}\n"))
        .collect();
    let cmdline = if options.is_empty() {
        String::new()
    } else {
        format!(
            "    cmdline: {options}
"
        )
    };
    fs::write(
        files.join("boot/limine.conf"),
        format!(
            "timeout: 0\n\n/Minux\n    protocol: limine\n    path: boot():/boot/kernel\n{cmdline}{modules}"
        ),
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
    let done = dir.join("verified");
    if done.exists() {
        return Ok(dir.into());
    }
    fs::create_dir_all(dir)?;
    let archive = dir.join("archive.tar.gz");
    check(
        Command::new("curl")
            .args(["-fsSL", "-o"])
            .arg(&archive)
            .arg(url),
    )?;
    let hash = format!("{:x}", Sha256::digest(fs::read(&archive)?));
    if hash != sha256 {
        return Err(format!("{url} has SHA-256 {hash}, expected {sha256}").into());
    }
    check(
        Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(dir),
    )?;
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
