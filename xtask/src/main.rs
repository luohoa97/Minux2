//! Host-side build, image, run and test commands. See the README.

use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const LIMINE_VERSION: &str = "12.12.0";
const LIMINE_SHA256: &str = "c79f417dbda8f431c6907f1306da83205fe4200130d7d5011786d290e860ff40";

const TEST_TIMEOUT: Duration = Duration::from_secs(30);

/// QEMU's exit codes for the kernel's `qemu::ExitCode` values.
const SUCCESS: i32 = 33;
const FAILURE: i32 = 35;

struct Test {
    name: &'static str,
    /// Kernel command line.
    options: &'static str,
    exit: i32,
    /// Serial output must contain all of these, in this order.
    output: &'static [&'static str],
    /// The same for the second port, which has a driver in userspace.
    second_output: &'static [&'static str],
}

impl Test {
    /// Most tests pass if they get to the end.
    const DEFAULT: Self = Self {
        name: "",
        options: "",
        exit: SUCCESS,
        output: &[],
        second_output: &[],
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
    ipc_test!("ipc-calls", 10),
    ipc_test!("ipc-calls", 10, slow),
    ipc_test!("ipc-death", 11),
    ipc_test!("ipc-death", 11, slow),
    ipc_test!("ipc-rules", 12),
    ipc_test!("ipc-rules", 12, slow),
    program_test!("ipc-notify", 13),
    ipc_test!("ipc-capabilities", 14),
    ipc_test!("ipc-capabilities", 14, slow),
    program_test!("capabilities", 20),
    program_test!("regions", 21),
    program_test!("mappings", 22),
    program_test!("devices", 23),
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
        Some("build") => build_guest()
            .and_then(|()| image(None))
            .map(|iso| println!("{}", iso.display())),
        Some("run") => run(),
        Some("test") => test(),
        Some("verify") => verify(),
        _ => Err("usage: cargo xtask <build|run|test|verify>".into()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    build_guest()?;
    let iso = image(None)?;
    println!("Booting Minux. Press Ctrl-A then X to quit.");
    // Both serial ports and QEMU's own prompt share the terminal.
    check(
        qemu(&iso)
            .args(["-chardev", "stdio,mux=on,signal=off,id=terminal"])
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

fn test() -> Result<()> {
    check(Command::new(env!("CARGO")).current_dir(root()).args([
        "test",
        "--quiet",
        "--package",
        "kcore",
    ]))?;
    build_guest()?;
    let isos = TESTS
        .iter()
        .map(|test| image(Some(test)))
        .collect::<Result<Vec<_>>>()?;
    // Each test is its own single-CPU virtual machine, so they run in parallel.
    let results: Vec<Result<()>> = thread::scope(|scope| {
        let running: Vec<_> = TESTS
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
    for (test, result) in TESTS.iter().zip(results) {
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
        return Err(format!("{failed} of {} tests failed", TESTS.len()).into());
    }
    println!("{} tests passed", TESTS.len());
    Ok(())
}

fn run_test(test: &Test, iso: &Path) -> Result<()> {
    let log = iso.with_extension("log");
    let second_log = iso.with_extension("second.log");
    let mut qemu = qemu(iso)
        .arg("-serial")
        .arg(format!("file:{}", log.display()))
        .arg("-serial")
        .arg(format!("file:{}", second_log.display()))
        .args(["-monitor", "none"])
        .args(["-device", "isa-debug-exit,iobase=0xf4,iosize=0x04"])
        .stdin(Stdio::null())
        .spawn()
        .map_err(|e| format!("qemu-system-x86_64: {e}"))?;

    let start = Instant::now();
    let status = loop {
        if let Some(status) = qemu.try_wait()? {
            break Some(status);
        }
        if start.elapsed() > TEST_TIMEOUT {
            qemu.kill()?;
            qemu.wait()?;
            break None;
        }
        thread::sleep(Duration::from_millis(20));
    };

    let output = String::from_utf8_lossy(&fs::read(&log)?).into_owned();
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
        .args(["-display", "none", "-no-reboot", "-net", "none", "-cdrom"])
        .arg(iso);
    command
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

/// Programs that others contain, so they get built first.
const EMBEDDED: &[&str] = &["adder", "demo", "ipc", "names", "probe", "serial"];

/// Programs that the kernel can start first.
const FIRST_PROGRAMS: &[&str] = &["init", "tests"];

const TARGET: &str = "x86_64-unknown-none";

/// Builds the kernel and the user programs.
fn build_guest() -> Result<()> {
    build(EMBEDDED)?;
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
            .env("MINUX_PROGRAMS", target.join(TARGET).join("release"))
            .env(
                "CARGO_TARGET_X86_64_UNKNOWN_NONE_RUSTFLAGS",
                "-Crelocation-model=static",
            ),
    )
}

/// Packs the built kernel into a bootable ISO, for a test or for a normal boot.
fn image(test: Option<&Test>) -> Result<PathBuf> {
    let target = root().join("target");
    let limine = limine(&target)?;
    let name = test.map_or("minux".into(), |test| format!("test-{}", test.name));
    let files = target.join("images").join(&name);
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
    let cmdline = test.map_or(String::new(), |test| {
        format!("    cmdline: {}\n", test.options)
    });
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
    let dir = target.join(format!("limine-{LIMINE_VERSION}"));
    let files = dir.join("limine-binary");
    let done = dir.join("verified");
    if done.exists() {
        return Ok(files);
    }
    fs::create_dir_all(&dir)?;
    let archive = dir.join("limine-binary.tar.gz");
    let url = format!(
        "https://github.com/Limine-Bootloader/Limine/releases/download/v{LIMINE_VERSION}/limine-binary.tar.gz"
    );
    check(
        Command::new("curl")
            .args(["-fsSL", "-o"])
            .arg(&archive)
            .arg(url),
    )?;
    let hash = format!("{:x}", Sha256::digest(fs::read(&archive)?));
    if hash != LIMINE_SHA256 {
        return Err(format!("Limine download has SHA-256 {hash}, expected {LIMINE_SHA256}").into());
    }
    check(
        Command::new("tar")
            .arg("-xzf")
            .arg(&archive)
            .arg("-C")
            .arg(&dir),
    )?;
    fs::write(done, "")?;
    Ok(files)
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
