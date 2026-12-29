use build_c::{Library, export_headers};
use std::{
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
};

/// The same files as in its own `meson.build`.
const FILES: &[&str] = &[
    "src/compose/parser",
    "src/compose/paths",
    "src/compose/state",
    "src/compose/table",
    "src/xkbcomp/action",
    "src/xkbcomp/ast-build",
    "src/xkbcomp/compat",
    "src/xkbcomp/expr",
    "src/xkbcomp/include",
    "src/xkbcomp/keycodes",
    "src/xkbcomp/keymap",
    "src/xkbcomp/keymap-dump",
    "src/xkbcomp/keywords",
    "src/xkbcomp/rules",
    "src/xkbcomp/scanner",
    "src/xkbcomp/symbols",
    "src/xkbcomp/types",
    "src/xkbcomp/vmod",
    "src/xkbcomp/xkbcomp",
    "src/atom",
    "src/context",
    "src/context-priv",
    "src/keysym",
    "src/keysym-case-mappings",
    "src/keysym-utf",
    "src/keymap",
    "src/keymap-compare",
    "src/keymap-priv",
    "src/rmlvo",
    "src/scanner-utils",
    "src/state",
    "src/text",
    "src/utf8",
    "src/utf8-decoding",
    "src/utils",
    "src/utils-paths",
];

fn main() {
    export_headers(&["source/include"]);
    let mut library = Library::new()
        .flag("-w")
        // Every file expects it to be there already.
        .flag("-include")
        .flag("config.h")
        .include("config")
        .include("source/include")
        .include("source/src")
        .include("source/src/xkbcomp")
        .include("source");
    for file in FILES {
        library = library.file(format!("source/{file}.c"));
    }
    library.file("config/parser.c").compile("xkbcommon");

    // A list of the files in `data`, by their path from there.
    println!("cargo:rerun-if-changed=data");
    let data = Path::new(&env::var("CARGO_MANIFEST_DIR").unwrap()).join("data");
    let mut files = Vec::new();
    find_files(&data, &mut files);
    files.sort();
    let mut list = String::from("&[");
    for file in &files {
        let name = file.strip_prefix(&data).unwrap();
        write!(list, "({name:?}, include_bytes!({file:?})),").unwrap();
    }
    list.push(']');
    let out = env::var("OUT_DIR").unwrap();
    fs::write(Path::new(&out).join("layouts.rs"), list).unwrap();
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
