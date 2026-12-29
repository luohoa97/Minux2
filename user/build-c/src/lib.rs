//! Compiles C code for Minux, against the headers in `libc-shim`. For build
//! scripts.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
};

/// No AVX, which Minux doesn't save when it switches threads, and none of the
/// extras that need more from a C library.
const FLAGS: &[&str] = &[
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
    // GCC 14 and later refuse these anyway. Older ones only warn, which nobody sees.
    "-Werror=implicit-function-declaration",
    "-Werror=implicit-int",
    "-Werror=int-conversion",
    "-Werror=incompatible-pointer-types",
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

    /// Compiles everything, and links it into whatever uses this crate.
    pub fn compile(self, name: &str) {
        println!("cargo:rerun-if-env-changed=CC");
        println!("cargo:rerun-if-env-changed=AR");
        let compiler = env::var("CC").unwrap_or_else(|_| "cc".into());
        let out = PathBuf::from(variable("OUT_DIR"));
        // Next to this crate, wherever that is checked out.
        let headers = Path::new(env!("CARGO_MANIFEST_DIR")).join("../libc-shim/include");
        let own = Command::new(&compiler)
            .arg("-print-file-name=include")
            .output()
            .unwrap_or_else(|e| panic!("{name} needs a C compiler, but {compiler} fails: {e}"));
        let own = String::from_utf8(own.stdout).unwrap();
        let mut includes = self.includes;
        includes.push(headers);
        for dir in &includes {
            println!("cargo:rerun-if-changed={}", dir.display());
        }
        includes.push(own.trim().into());

        let object = |i: usize, file: &Path| {
            let name = file.file_stem().unwrap().to_str().unwrap();
            out.join(format!("{i}-{name}.o"))
        };
        let compile = |i: usize, (file, flags): &(PathBuf, Vec<String>)| {
            let mut command = Command::new(&compiler);
            command.args(FLAGS).args(&self.flags).args(flags);
            for include in &includes {
                command.arg("-isystem").arg(include);
            }
            let status = command.arg(file).arg("-o").arg(object(i, file)).status();
            assert!(
                status.unwrap().success(),
                "can't compile {}",
                file.display()
            );
        };
        let files: Vec<_> = self.files.iter().enumerate().collect();
        for (_, (file, _)) in &files {
            println!("cargo:rerun-if-changed={}", file.display());
        }
        let jobs = env::var("NUM_JOBS").ok().and_then(|n| n.parse().ok());
        let jobs = jobs.unwrap_or(1_usize).max(1);
        let compile = &compile;
        thread::scope(|scope| {
            for part in files.chunks(files.len().div_ceil(jobs).max(1)) {
                scope.spawn(move || part.iter().for_each(|(i, file)| compile(*i, file)));
            }
        });

        let library = out.join(format!("lib{name}.a"));
        // It would keep files that are gone.
        let _ = fs::remove_file(&library);
        let archiver = env::var("AR").unwrap_or_else(|_| "ar".into());
        let status = Command::new(&archiver)
            .arg("crs")
            .arg(&library)
            .args(files.iter().map(|(i, (file, _))| object(*i, file)))
            .status()
            .unwrap_or_else(|e| panic!("{name} needs {archiver}: {e}"));
        assert!(status.success(), "{archiver} can't make {name}");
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

fn variable(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("{name} isn't set"))
}
