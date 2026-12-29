use build_c::Library;
use std::{env, fs, path::Path};

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    println!("cargo:rerun-if-changed=generated/files");

    let mut library = Library::new()
        .flag("-DHAVE_CONFIG_H")
        .flag("-DSYSCONFDIR=\"/etc\"")
        // It would look for the keys of Linux's own console.
        .flag("-U__linux__")
        .include("generated")
        .include("generated/src")
        .include("generated/lib")
        .include("source/lib")
        .uses("ncurses");
    let source = Path::new(&dir).join("source");
    let all = fs::read_dir(source.join("src")).unwrap();
    let mut files: Vec<_> = all.map(|file| file.unwrap().path()).collect();
    files.retain(|path| path.extension().is_some_and(|e| e == "c"));
    files.sort();
    let list = fs::read_to_string("generated/files").unwrap();
    files.extend(list.lines().map(|file| source.join(file)));
    for file in files {
        library = library.file(file);
    }
    library.compile("nano");
}
