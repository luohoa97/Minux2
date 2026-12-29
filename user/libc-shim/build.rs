use build_c::Library;
use std::{fs, path::Path};

/// Compiles the parts that come from musl.
fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    let source = Path::new(&dir).join("musl/source");
    println!("cargo:rerun-if-changed={}", source.display());
    let mut library = Library::new()
        .flag("-w")
        .flag("-include")
        .flag(&format!("{dir}/musl/glue/musl.h"))
        .include("musl/glue")
        .file("musl/glue/support.c");
    let mut files = Vec::new();
    for part in fs::read_dir(source).unwrap() {
        let all = fs::read_dir(part.unwrap().path()).unwrap();
        files.extend(all.map(|file| file.unwrap().path()));
    }
    files.retain(|path| path.extension().is_some_and(|e| e == "c"));
    files.sort();
    for file in files {
        library = library.file(file);
    }
    library.compile("musl");
}
