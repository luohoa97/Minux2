use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
};

/// No AVX, which Minux doesn't save when it switches threads, and none of the
/// extras that need a full C library.
const FLAGS: &[&str] = &[
    "-c",
    "-O2",
    "-w",
    "-std=gnu11",
    "-march=x86-64",
    "-nostdinc",
    "-ffreestanding",
    "-fno-pic",
    "-fno-pie",
    "-fno-stack-protector",
    "-fcf-protection=none",
    "-fno-asynchronous-unwind-tables",
    "-U_FORTIFY_SOURCE",
    "-DNORMALUNIX",
    "-DLINUX",
];

fn main() {
    let dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    println!("cargo:rustc-link-arg-bins=-T{}/../user.ld", dir.display());
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    println!("cargo:rerun-if-env-changed=CC");
    for changed in ["source", "glue", "../libc-shim/include"] {
        println!("cargo:rerun-if-changed={changed}");
    }

    let compiler = env::var("CC").unwrap_or_else(|_| "cc".into());
    let own = Command::new(&compiler)
        .arg("-print-file-name=include")
        .output()
        .unwrap_or_else(|e| panic!("Doom needs a C compiler, but {compiler} fails: {e}"));
    let own = String::from_utf8(own.stdout).unwrap();
    // `glue` comes first: it replaces some headers.
    let includes = [
        dir.join("glue"),
        dir.join("source"),
        dir.join("../libc-shim/include"),
        PathBuf::from(own.trim()),
    ];

    let mut files = Vec::new();
    for part in ["source", "glue"] {
        let all = fs::read_dir(dir.join(part)).unwrap();
        let all = all.map(|file| file.unwrap().path());
        files.extend(all.filter(|path| path.extension().is_some_and(|e| e == "c")));
    }
    files.sort();
    let object = |file: &Path| {
        let name = file.file_stem().unwrap().to_str().unwrap();
        out.join(format!("{name}.o"))
    };
    let compile = |file: &PathBuf| {
        let mut command = Command::new(&compiler);
        command.args(FLAGS);
        for include in &includes {
            command.arg("-isystem").arg(include);
        }
        // Quoted includes look next to the file first, which is fine, because the
        // replaced ones aren't there.
        let status = command.arg(file).arg("-o").arg(object(file)).status();
        assert!(
            status.unwrap().success(),
            "can't compile {}",
            file.display()
        );
    };
    let jobs = env::var("NUM_JOBS").ok().and_then(|n| n.parse().ok());
    let jobs = jobs.unwrap_or(1_usize).max(1);
    thread::scope(|scope| {
        for part in files.chunks(files.len().div_ceil(jobs)) {
            scope.spawn(move || part.iter().for_each(compile));
        }
    });
    for file in &files {
        println!("cargo:rustc-link-arg-bins={}", object(file).display());
    }
}
