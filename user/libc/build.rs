use build_c::Library;
use std::{fs, path::Path};

/// Compiles the parts that come from musl.
fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let source = Path::new(&dir).join("musl/source");
    println!("cargo:rerun-if-changed={}", source.display());
    let mut library = Library::new()
        .flag("-include")
        .flag(&format!("{dir}/musl/glue/musl.h"))
        .include("musl/glue")
        .include("musl/source/internal")
        // Without a value, like in the files that define these themselves.
        .flag("-D_GNU_SOURCE=")
        .flag("-D_BSD_SOURCE=")
        // Otherwise the compiler can turn a function into a call to itself.
        .flag("-fno-builtin")
        // It may not assume that `fenv.h` is never used.
        .flag("-frounding-math");
    let mut files = Vec::new();
    for dir in fs::read_dir(source).unwrap().map(|dir| dir.unwrap().path()) {
        let all = fs::read_dir(dir).unwrap();
        files.extend(all.map(|file| file.unwrap().path()));
    }
    let glue = fs::read_dir(Path::new(&dir).join("musl/glue")).unwrap();
    files.extend(glue.map(|file| file.unwrap().path()));
    files.retain(|path| path.extension().is_some_and(|e| e == "c"));
    files.sort();
    for file in files {
        let flags = flags(file.file_stem().unwrap().to_str().unwrap());
        library = library.file_with(file, flags);
    }
    library.compile("musl");
}

/// What `musl/glue` needs to know about some files.
fn flags(file: &str) -> &'static [&'static str] {
    match file {
        // These look into a `FILE`.
        "scan" | "vfscanf" | "vfwscanf" | "vsscanf" | "vswscanf" | "__uflow" | "__toread"
        | "fgetwc" | "ungetwc" | "fwide" | "shgetc" | "intscan" | "floatscan" | "wcstol"
        | "wcstod" | "strtol" | "strtod" | "print" | "vfprintf" | "vfwprintf" | "vsnprintf"
        | "vswprintf" | "fwrite" | "fputwc" | "__towrite" | "__overflow" => &["-DMINUX_INNER_FILE"],
        "exp10" | "exp10f" | "exp10l" | "remainder" | "remainderf" => &["-DMINUX_MATH_ALIAS"],
        // One of its variables has the name of a function in `strings.h`.
        "__tz" => &["-DMINUX_ZONES"],
        _ => &[],
    }
}
