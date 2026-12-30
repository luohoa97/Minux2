//! Compiles C code for Minux, against the headers in `minux-libc`. For build
//! scripts.

pub mod clang;
pub mod headers;
pub mod record;

use record::{Headers, Record};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Output},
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
    // Nothing of this computer, such as its GCC, which Clang would look for.
    "--sysroot=/none",
    "-c",
    "-O2",
    "-march=x86-64",
    "-nostdinc",
    "-fno-pic",
    "-fno-pie",
    "-fno-stack-protector",
    "-fno-math-errno",
    // Rust doesn't know the long ones, and the C library is one for both.
    "-mlong-double-64",
    "-fcf-protection=none",
    "-fno-asynchronous-unwind-tables",
    "-U_FORTIFY_SOURCE",
    // See `math.h`.
    "-DMINUX_IN_RUST",
];

const C_FLAGS: &[&str] = &[
    "-std=gnu11",
    "-ffreestanding",
    // Freestanding turns these off, but the C library has the real ones.
    "-fbuiltin",
    // Clang refuses most of these anyway, but a `-Wno-` could turn them off.
    "-Werror=implicit-function-declaration",
    "-Werror=implicit-int",
    "-Werror=int-conversion",
    "-Werror=incompatible-pointer-types",
    // Clang counts a missing `const` as one of those.
    "-Wno-error=incompatible-pointer-types-discards-qualifiers",
];

const CPP_FLAGS: &[&str] = &["-std=gnu++17", "-nostdinc++"];

/// C and C++ files that become one static library. Those that end in `.cc` or `.cpp` are C++.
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
        let out = PathBuf::from(variable("OUT_DIR"));
        let includes = self.includes;
        for dir in includes.iter().chain([&headers()]) {
            println!("cargo:rerun-if-changed={}", dir.display());
        }
        let is_cpp = |file: &Path| file.extension().is_some_and(|e| e == "cc" || e == "cpp");
        let c = self.files.iter().any(|(file, _)| !is_cpp(file));
        let c = c.then(|| Compiler::c(name, &includes));
        // Only libraries that need it, so that the others build without it.
        let cpp = self.files.iter().any(|(file, _)| is_cpp(file));
        let cpp = cpp.then(|| Compiler::cpp(name, &includes));

        let mut objects = Vec::new();
        for (file, flags) in &self.files {
            println!("cargo:rerun-if-changed={}", file.display());
            let compiler = if is_cpp(file) { &cpp } else { &c };
            let compiler = compiler.as_ref().unwrap();
            let own = FLAGS.iter().chain(compiler.flags);
            let mut arguments: Vec<_> = own.map(|flag| (*flag).into()).collect();
            arguments.extend(self.flags.iter().chain(flags).cloned());
            for include in &compiler.includes {
                arguments.extend(["-isystem".into(), path_text(include)]);
            }
            arguments.push(path_text(file));
            let record = Record::new(&compiler.setup, &arguments);
            let stem = path_text(file.file_stem().unwrap().as_ref());
            let object = out.join(format!("{stem}-{}.o", record.id()));
            objects.push((object, &compiler.command, record, arguments));
        }
        let libc = Headers::new(headers(), out.join("headers"));
        let headers = Mutex::new(BTreeSet::new());
        let compile =
            |(object, compiler, record, arguments): &(PathBuf, &PathBuf, Record, Vec<_>)| {
                let used = record.up_to_date(object, &libc).unwrap_or_else(|| {
                    record.compile(object, &libc, |list| {
                        let mut command = Command::new(compiler);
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

struct Compiler {
    command: PathBuf,
    flags: &'static [&'static str],
    /// Where it finds headers, its own last.
    includes: Vec<PathBuf>,
    /// See [`record::setup`].
    setup: u64,
}

impl Compiler {
    fn c(name: &str, includes: &[PathBuf]) -> Self {
        let mut includes = includes.to_vec();
        includes.push(headers());
        Self::new(name, clang::tool("clang"), C_FLAGS, includes)
    }

    fn cpp(name: &str, includes: &[PathBuf]) -> Self {
        // They come before the C library's, because some wrap those with the same name.
        let mut includes = includes.to_vec();
        includes.extend(cpp_headers());
        includes.push(headers());
        Self::new(name, clang::tool("clang++"), CPP_FLAGS, includes)
    }

    fn new(
        name: &str,
        command: PathBuf,
        flags: &'static [&'static str],
        mut includes: Vec<PathBuf>,
    ) -> Self {
        println!("cargo:rerun-if-changed={}", command.display());
        let own = output(name, &command, &["-print-file-name=include"]).stdout;
        let own = String::from_utf8(own).unwrap();
        let version = output(name, &command, &["--version"]).stdout;
        let own = PathBuf::from(own.trim());
        // The C library's come after all others, so a new one there hides nothing but one of
        // the compiler.
        let ours = includes.pop().unwrap();
        let hides = |name: &PathBuf| ours.join(name.file_name().unwrap()).exists();
        let mut version = version;
        for name in record::names(std::slice::from_ref(&own))
            .iter()
            .filter(|name| hides(name))
        {
            version.extend(path_text(name).bytes());
        }
        let setup = record::setup(&version, &includes);
        includes.extend([ours, own]);
        Self {
            command,
            flags,
            includes,
            setup,
        }
    }
}

/// The C library's. It's next to this crate, wherever that is checked out.
fn headers() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../libc/include")
}

/// Those of the C++ library, and before them its settings for Minux. Nothing here links that
/// library, so it's only good for code that needs no more than headers.
fn cpp_headers() -> [PathBuf; 2] {
    let settings = Path::new(env!("CARGO_MANIFEST_DIR")).join("libc++");
    [settings, clang::cpp_headers()]
}

fn output(name: &str, compiler: &Path, arguments: &[&str]) -> Output {
    let output = Command::new(compiler).args(arguments).output();
    output.unwrap_or_else(|e| {
        let compiler = compiler.display();
        panic!("{name} can't run {compiler}: {e}. `cargo xtask build` downloads it")
    })
}

/// Tells crates that depend on this one where its headers are. `links` in
/// `Cargo.toml` must be the name of the library.
pub fn export_headers(dirs: &[&str]) {
    let crate_dir = PathBuf::from(variable("CARGO_MANIFEST_DIR"));
    let dirs = env::join_paths(dirs.iter().map(|dir| crate_dir.join(dir))).unwrap();
    println!("cargo:include={}", dirs.to_str().unwrap());
}

/// It hides everything, also what turns out to be a bug.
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
