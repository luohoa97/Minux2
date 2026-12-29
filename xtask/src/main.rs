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
    exit: i32,
    /// Serial output must contain all of these, in this order.
    output: &'static [&'static str],
}

const TESTS: &[Test] = &[
    Test {
        name: "boot",
        exit: SUCCESS,
        output: &["Minux 0.1.0\r\n", "test boot: ok"],
    },
    Test {
        name: "format",
        exit: SUCCESS,
        output: &["dec=-42 hex=0xdeadbeef str=ok"],
    },
    Test {
        name: "panic",
        exit: FAILURE,
        output: &["KERNEL PANIC", "selftest.rs", "deliberate test panic"],
    },
    Test {
        name: "nested-panic",
        exit: FAILURE,
        output: &["KERNEL PANIC"],
    },
    Test {
        name: "breakpoint",
        exit: SUCCESS,
        output: &["breakpoint at 0xffffffff8", "test breakpoint: ok"],
    },
    Test {
        name: "timer",
        exit: SUCCESS,
        output: &["ticks in one second", "test timer: ok"],
    },
    Test {
        name: "invalid-opcode",
        exit: FAILURE,
        output: &["invalid opcode (vector 6, error 0x0)"],
    },
    Test {
        name: "page-fault",
        exit: FAILURE,
        output: &[
            "faulting address 0x12345000",
            "page fault (vector 14, error 0x0)",
        ],
    },
    Test {
        name: "protection-fault",
        exit: FAILURE,
        output: &["general protection fault (vector 13, error 0x50)"],
    },
    Test {
        name: "double-fault",
        exit: FAILURE,
        output: &[
            "running on the emergency stack",
            "double fault (vector 8, error 0x0)",
        ],
    },
    Test {
        name: "frames",
        exit: SUCCESS,
        output: &["test frames: ok"],
    },
    Test {
        name: "paging",
        exit: SUCCESS,
        output: &["test paging: ok"],
    },
    Test {
        name: "read-unmapped",
        exit: FAILURE,
        output: &[
            "faulting address 0xfffffe0000000000",
            "page fault (vector 14, error 0x0)",
        ],
    },
    Test {
        name: "write-readonly",
        exit: FAILURE,
        output: &[
            "faulting address 0xfffffe0000000000",
            "page fault (vector 14, error 0x3)",
        ],
    },
    Test {
        name: "execute-data",
        exit: FAILURE,
        output: &[
            "faulting address 0xfffffe0000000000",
            "page fault (vector 14, error 0x11)",
        ],
    },
    Test {
        name: "write-code",
        exit: FAILURE,
        output: &[
            "faulting address 0xffffffff8",
            "page fault (vector 14, error 0x3)",
        ],
    },
    Test {
        name: "yield",
        exit: SUCCESS,
        output: &["test yield: ok"],
    },
    Test {
        name: "preempt",
        exit: SUCCESS,
        output: &["test preempt: ok"],
    },
    Test {
        name: "thread-reuse",
        exit: SUCCESS,
        output: &["test thread-reuse: ok"],
    },
    Test {
        name: "stack-overflow",
        exit: FAILURE,
        output: &[
            "running on the emergency stack",
            "thread 1 overflowed its stack",
            "double fault (vector 8, error 0x0)",
        ],
    },
    Test {
        name: "user",
        exit: SUCCESS,
        output: &[
            "hello from userspace",
            "bad syscalls were refused",
            "test user: ok",
        ],
    },
    Test {
        name: "user-faults",
        exit: SUCCESS,
        output: &["page fault", "test user-faults: ok"],
    },
    Test {
        name: "user-preempt",
        exit: SUCCESS,
        output: &["test user-preempt: ok"],
    },
    Test {
        name: "user-sse",
        exit: SUCCESS,
        output: &["test user-sse: ok"],
    },
    Test {
        name: "user-reuse",
        exit: SUCCESS,
        output: &["test user-reuse: ok"],
    },
    Test {
        name: "bad-elf",
        exit: SUCCESS,
        output: &["test bad-elf: ok"],
    },
    Test {
        name: "ipc-calls",
        exit: SUCCESS,
        output: &["normal and fast path:", "test ipc-calls: ok"],
    },
    Test {
        name: "ipc-death",
        exit: SUCCESS,
        output: &["normal and fast path:", "test ipc-death: ok"],
    },
    Test {
        name: "ipc-rules",
        exit: SUCCESS,
        output: &["normal and fast path:", "test ipc-rules: ok"],
    },
    Test {
        name: "ipc-notify",
        exit: SUCCESS,
        output: &["normal and fast path:", "test ipc-notify: ok"],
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
    check(qemu(&iso).args(["-serial", "mon:stdio"]))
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
        .map(|test| image(Some(test.name)))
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
    let mut qemu = qemu(iso)
        .arg("-serial")
        .arg(format!("file:{}", log.display()))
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
    let mut rest = output.as_str();
    for expected in test.output {
        let Some(at) = rest.find(expected) else {
            return Err(format!("missing {expected:?} in serial output:\n{output}").into());
        };
        rest = &rest[at + expected.len()..];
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

/// Programs loaded with the kernel, from `user/`.
const PROGRAMS: &[&str] = &["adder", "hello", "ipc", "probe"];

/// Builds the kernel and the user programs.
fn build_guest() -> Result<()> {
    check(
        Command::new(env!("CARGO"))
            .current_dir(root())
            .args(["build", "--quiet", "--release", "--package", "kernel"])
            .args(PROGRAMS.iter().flat_map(|name| ["--package", name]))
            .args(["--target", "x86_64-unknown-none", "--target-dir", "target"])
            .env(
                "CARGO_TARGET_X86_64_UNKNOWN_NONE_RUSTFLAGS",
                "-Crelocation-model=static",
            ),
    )
}

/// Packs the built kernel into a bootable ISO. `test` picks an in-kernel test.
fn image(test: Option<&str>) -> Result<PathBuf> {
    let target = root().join("target");
    let limine = limine(&target)?;
    let name = test.map_or("minux".into(), |test| format!("test-{test}"));
    let files = target.join("images").join(&name);
    fs::create_dir_all(files.join("boot"))?;
    for name in ["kernel"].iter().chain(PROGRAMS) {
        fs::copy(
            target.join("x86_64-unknown-none/release").join(name),
            files.join("boot").join(name),
        )?;
    }
    for file in ["limine-bios.sys", "limine-bios-cd.bin"] {
        fs::copy(limine.join(file), files.join("boot").join(file))?;
    }
    let modules: String = PROGRAMS
        .iter()
        .map(|name| format!("    module_path: boot():/boot/{name}\n    module_string: {name}\n"))
        .collect();
    let cmdline = test.map_or(String::new(), |test| format!("    cmdline: test={test}\n"));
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
