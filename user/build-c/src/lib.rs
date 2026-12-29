//! Compiles C code for Minux, against the headers in `libc-shim`. For build
//! scripts.

mod record;

use record::Record;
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
    "-c",
    "-O2",
    "-march=x86-64",
    "-nostdinc",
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
];

const C_FLAGS: &[&str] = &[
    "-std=gnu11",
    "-ffreestanding",
    // Freestanding turns these off, but the C library has the real ones.
    "-fbuiltin",
    // GCC 14 and later refuse these anyway. Older ones only warn, which nobody sees.
    "-Werror=implicit-function-declaration",
    "-Werror=implicit-int",
    "-Werror=int-conversion",
    "-Werror=incompatible-pointer-types",
];

/// The compiler brings the headers of its C++ library along.
const CPP_FLAGS: &[&str] = &[
    "-std=gnu++17",
    "-nostdinc++",
    // On most computers, those headers expect glibc. Minux is like version 2.23 in one way: it
    // has no functions called isinf and isnan, which some compilers look for otherwise.
    "-D__GLIBC_PREREQ(major,minor)=((minor)==23)",
    "-D__locale_t=locale_t",
];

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
        println!("cargo:rerun-if-env-changed=AR");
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
        let headers = Mutex::new(BTreeSet::new());
        let compile =
            |(object, compiler, record, arguments): &(PathBuf, &String, Record, Vec<_>)| {
                let used = record.up_to_date(object).unwrap_or_else(|| {
                    record.compile(object, |list| {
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
        let archiver = env::var("AR").unwrap_or_else(|_| "ar".into());
        let status = Command::new(&archiver)
            .arg("crs")
            .arg(&library)
            .args(objects.iter().map(|(object, ..)| object))
            .status()
            .unwrap_or_else(|e| panic!("{name} needs {archiver}: {e}"));
        assert!(status.success(), "{archiver} can't make {name}");
        println!("cargo:rustc-link-search=native={}", out.display());
        println!("cargo:rustc-link-lib=static={name}");
    }
}

struct Compiler {
    command: String,
    flags: &'static [&'static str],
    /// Where it finds headers, its own last.
    includes: Vec<PathBuf>,
    /// See [`record::setup`].
    setup: u64,
}

impl Compiler {
    fn c(name: &str, includes: &[PathBuf]) -> Self {
        println!("cargo:rerun-if-env-changed=CC");
        let command = env::var("CC").unwrap_or_else(|_| "cc".into());
        let mut includes = includes.to_vec();
        includes.push(headers());
        Self::new(name, command, C_FLAGS, includes)
    }

    fn cpp(name: &str, includes: &[PathBuf]) -> Self {
        println!("cargo:rerun-if-env-changed=CXX");
        let command = env::var("CXX").unwrap_or_else(|_| "c++".into());
        // They come before the C library's, because some wrap those with the same name.
        let mut includes = includes.to_vec();
        includes.extend(cpp_headers(name, &command));
        includes.push(headers());
        Self::new(name, command, CPP_FLAGS, includes)
    }

    fn new(
        name: &str,
        command: String,
        flags: &'static [&'static str],
        mut includes: Vec<PathBuf>,
    ) -> Self {
        let own = output(name, &command, &["-print-file-name=include"]).stdout;
        let own = String::from_utf8(own).unwrap();
        let version = output(name, &command, &["--version"]).stdout;
        let setup = record::setup(&version, &includes);
        includes.push(own.trim().into());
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
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../libc-shim/include")
}

/// The directories with the headers of the compiler's own C++ library. It only says where it
/// looks for all headers, and the others there are for this computer's C library.
fn cpp_headers(name: &str, compiler: &str) -> Vec<PathBuf> {
    let search = output(name, compiler, &["-E", "-v", "-x", "c++", "/dev/null"]).stderr;
    let search = String::from_utf8_lossy(&search);
    let lines = search.lines().filter_map(|line| line.strip_prefix(' '));
    let dirs = lines.map(|line| PathBuf::from(line.trim()));
    let is_cpp = |dir: &PathBuf| dir.is_dir() && dir.components().any(|c| c.as_os_str() == "c++");
    let dirs: Vec<_> = dirs.filter(is_cpp).collect();
    assert!(!dirs.is_empty(), "{compiler} has no C++ library");
    dirs
}

fn output(name: &str, compiler: &str, arguments: &[&str]) -> Output {
    let output = Command::new(compiler).args(arguments).output();
    output.unwrap_or_else(|e| panic!("{name} needs a compiler, but {compiler} fails: {e}"))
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
