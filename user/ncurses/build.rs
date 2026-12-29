use build_c::{Library, export_headers};
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn main() {
    export_headers(&["generated"]);
    let mut library = Library::new()
        .flag("-DHAVE_CONFIG_H")
        .flag("-DBUILDING_NCURSES")
        .flag("-D_BSD_SOURCE")
        .flag("-DNDEBUG")
        .flag("-DNCURSES_STATIC")
        .include("generated")
        .include("source/ncurses")
        .include("source/include");
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    let mut files = Vec::new();
    for dir in ["generated", "source/ncurses"] {
        find(&Path::new(&root).join(dir), &mut files);
    }
    files.sort();
    for file in files {
        library = library.file(file);
    }
    library.compile("ncurses");
}

/// Adds all C files in there.
fn find(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            find(&path, files);
        } else if path.extension().is_some_and(|e| e == "c") {
            files.push(path);
        }
    }
}
