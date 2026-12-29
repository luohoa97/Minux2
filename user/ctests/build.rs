use build_c::Library;
use std::{
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    Library::new()
        .flag("-Wall")
        .flag("-Werror")
        // Otherwise the compiler works out the results itself.
        .flag("-fno-builtin")
        .uses("pixman")
        .uses("wayland")
        .uses("xkbcommon")
        .file("c/files.c")
        .file("c/keyboard.c")
        .file("c/library.c")
        .file("c/pictures.c")
        .file("c/text.c")
        .file("c/waiting.c")
        .file("c/wayland.c")
        .compile("ctests");

    // A list of the files in `data`, by their path from there.
    println!("cargo:rerun-if-changed=data");
    let data = Path::new(&dir).join("data");
    let mut files = Vec::new();
    find_files(&data, &mut files);
    files.sort();
    let mut list = String::from("&[");
    for file in &files {
        let name = file.strip_prefix(&data).unwrap();
        write!(list, "({name:?}, include_bytes!({file:?})),").unwrap();
    }
    list.push(']');
    let out = std::env::var("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("data.rs"), list).unwrap();
}

fn find_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            find_files(&path, files);
        } else if path.extension().is_none() {
            files.push(path);
        }
    }
}
