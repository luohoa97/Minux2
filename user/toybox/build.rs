use build_c::Library;
use std::{env, fs, path::Path};

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");

    // `glue` has headers that only toybox wants. Each function gets its own section,
    // so that those nobody calls don't need the rest of Linux.
    let mut library = Library::new()
        // It has one of these on purpose.
        // Its own build does that too. Without it, `cksum` reads outside of its table.
        .flag("-funsigned-char")
        .flag("-Wno-incompatible-pointer-types-discards-qualifiers")
        .flag("-include")
        .flag(&format!("{dir}/glue/linux.h"))
        .flag("-ffunction-sections")
        .flag("-fdata-sections")
        .uses("mbedtls")
        .include("glue")
        .include("source")
        .file("glue/glue.c");
    let source = Path::new(&dir).join("source");
    let mut files = Vec::new();
    find_files(&source, &mut files);
    files.sort();
    for file in files {
        library = library.file(file);
    }
    library.compile("toybox");
}

fn find_files(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            find_files(&path, files);
        } else if path.extension().is_some_and(|e| e == "c") {
            files.push(path);
        }
    }
}
