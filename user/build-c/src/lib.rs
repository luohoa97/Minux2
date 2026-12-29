//! Compiles C code for Minux, against the headers in `libc-shim`. For build
//! scripts.

pub mod clang;
mod record;

use record::Record;
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

/// No AVX, which Minux doesn't save when it switches threads, and none of the
/// extras that need more from a C library.
const FLAGS: &[&str] = &[
    // What the headers and the ports expect, wherever this gets built.
    "--target=x86_64-unknown-linux-gnu",
    "-c",
    "-O2",
    "-std=gnu11",
    "-march=x86-64",
    "-nostdinc",
    "-ffreestanding",
    // Freestanding turns these off, but the C library has the real ones.
    "-fbuiltin",
    "-fno-pic",
    "-fno-pie",
    "-fno-stack-protector",
    "-fno-math-errno",
    // The C library is written in Rust, which doesn't know the long ones.
    "-mlong-double-64",
    "-fcf-protection=none",
    "-fno-asynchronous-unwind-tables",
    "-U_FORTIFY_SOURCE",
    // See `math.h`.
    "-DMINUX_IN_RUST",
    // Clang refuses most of these anyway, but a `-Wno-` could turn them off.
    "-Werror=implicit-function-declaration",
    "-Werror=implicit-int",
    "-Werror=int-conversion",
    "-Werror=incompatible-pointer-types",
    // Clang counts a missing `const` as one of those.
    "-Wno-error=incompatible-pointer-types-discards-qualifiers",
];

/// C files that become one static library.
pub struct Library {
    dir: PathBuf,
    flags: Vec<String>,
    includes: Vec<PathBuf>,
    files: Vec<(PathBuf, Vec<String>)>,
}

impl Default for Library {
    fn default() -> Self {
        Self::new()
    }
}

impl Library {
    /// All paths are relative to the crate that is being built.
    pub fn new() -> Self {
        Self {
            dir: variable("CARGO_MANIFEST_DIR").into(),
            flags: Vec::new(),
            includes: Vec::new(),
            files: Vec::new(),
        }
    }

    /// Passes this to the compiler for every file.
    pub fn flag(mut self, flag: &str) -> Self {
        refuse_silence(flag);
        self.flags.push(flag.into());
        self
    }

    /// Finds headers there. The first directory wins, and all of them come before
    /// the C library.
    pub fn include(mut self, dir: impl AsRef<Path>) -> Self {
        self.includes.push(self.dir.join(dir));
        self
    }

    /// Finds the headers of a library that is a dependency of this crate.
    pub fn uses(mut self, library: &str) -> Self {
        let name = library.to_uppercase().replace('-', "_");
        let dirs = variable(&format!("DEP_{name}_INCLUDE"));
        self.includes.extend(env::split_paths(&dirs));
        self
    }

    pub fn file(self, file: impl AsRef<Path>) -> Self {
        self.file_with(file, &[])
    }

    /// The same, with more flags only for this file.
    pub fn file_with(mut self, file: impl AsRef<Path>, flags: &[&str]) -> Self {
        flags.iter().for_each(|flag| refuse_silence(flag));
        let flags = flags.iter().map(|flag| (*flag).into()).collect();
        self.files.push((self.dir.join(file), flags));
        self
    }

    /// Compiles everything, and links it into whatever uses this crate. Files that
    /// come out the same as last time aren't compiled again, see [`record`].
    pub fn compile(self, name: &str) {
        println!("cargo:rerun-if-env-changed={}", clang::VARIABLE);
        let compiler = clang::tool("clang");
        println!("cargo:rerun-if-changed={}", compiler.display());
        let out = PathBuf::from(variable("OUT_DIR"));
        // Next to this crate, wherever that is checked out.
        let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../libc-shim/include");
        let own = Command::new(&compiler)
            .arg("-print-file-name=include")
            .output()
            .unwrap_or_else(|e| {
                let compiler = compiler.display();
                panic!("can't run {compiler}: {e}. `cargo xtask build` downloads it")
            });
        let own = String::from_utf8(own.stdout).unwrap();
        let mut includes = self.includes;
        includes.push(headers);
        for dir in &includes {
            println!("cargo:rerun-if-changed={}", dir.display());
        }
        let version = Command::new(&compiler).arg("--version").output().unwrap();
        let setup = record::setup(&version.stdout, &includes);
        includes.push(own.trim().into());

        let mut objects = Vec::new();
        for (file, flags) in &self.files {
            println!("cargo:rerun-if-changed={}", file.display());
            let mut arguments: Vec<_> = FLAGS.iter().map(|flag| (*flag).into()).collect();
            arguments.extend(self.flags.iter().chain(flags).cloned());
            for include in &includes {
                arguments.extend(["-isystem".into(), path_text(include)]);
            }
            arguments.push(path_text(file));
            let record = Record::new(&setup, &arguments);
            let stem = path_text(file.file_stem().unwrap().as_ref());
            let object = out.join(format!("{stem}-{}.o", record.id()));
            objects.push((object, record, arguments));
        }
        let headers = Mutex::new(BTreeSet::new());
        let compile = |(object, record, arguments): &(PathBuf, Record, Vec<String>)| {
            let used = record.up_to_date(object).unwrap_or_else(|| {
                record.compile(object, |list| {
                    let mut command = Command::new(&compiler);
                    command.args(arguments).arg("-o").arg(object);
                    let status = command.arg("-MD").arg("-MF").arg(list).status();
                    let file = arguments.last().unwrap();
                    assert!(status.unwrap().success(), "can't compile {file}");
                })
            });
            headers.lock().unwrap().extend(used);
        };
        let jobs = env::var("NUM_JOBS").ok().and_then(|n| n.parse().ok());
        let jobs = jobs.unwrap_or(1_usize).max(1);
        let next = AtomicUsize::new(0);
        thread::scope(|scope| {
            for _ in 0..jobs.min(objects.len()) {
                scope.spawn(|| {
                    while let Some(object) = objects.get(next.fetch_add(1, Ordering::Relaxed)) {
                        compile(object);
                    }
                });
            }
        });
        // Those beside the source too, which aren't in any of the directories above.
        for header in headers.into_inner().unwrap() {
            println!("cargo:rerun-if-changed={header}");
        }

        let library = out.join(format!("lib{name}.a"));
        // It would keep files that are gone.
        let _ = fs::remove_file(&library);
        let archiver = clang::tool("llvm-ar");
        let status = Command::new(&archiver)
            .arg("crs")
            .arg(&library)
            .args(objects.iter().map(|(object, ..)| object))
            .status()
            .unwrap_or_else(|e| panic!("can't run {}: {e}", archiver.display()));
        assert!(status.success(), "llvm-ar can't make {name}");
        println!("cargo:rustc-link-search=native={}", out.display());
        println!("cargo:rustc-link-lib=static={name}");
    }
}

/// Tells crates that depend on this one where its headers are. `links` in
/// `Cargo.toml` must be the name of the library.
pub fn export_headers(dirs: &[&str]) {
    let crate_dir = PathBuf::from(variable("CARGO_MANIFEST_DIR"));
    let dirs = env::join_paths(dirs.iter().map(|dir| crate_dir.join(dir))).unwrap();
    println!("cargo:include={}", dirs.to_str().unwrap());
}

/// Before GCC 14, `-w` also turns off the errors in `FLAGS`. So code could compile here
/// and nowhere else.
fn refuse_silence(flag: &str) {
    assert!(
        flag != "-w",
        "turn off single warnings with -Wno- instead of all with -w"
    );
}

fn path_text(path: &Path) -> String {
    let text = path.to_str();
    text.unwrap_or_else(|| panic!("{path:?} isn't UTF-8"))
        .into()
}

fn variable(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("{name} isn't set"))
}
