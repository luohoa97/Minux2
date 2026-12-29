use build_c::{Library, export_headers};
use std::{env, fs, path::Path};

const PARTS: &[&str] = &[
    "check",
    "common",
    "delta",
    "lz",
    "lzma",
    "rangecoder",
    "simple",
];

fn main() {
    export_headers(&["source/src/liblzma/api"]);
    let mut library = Library::new()
        .flag("-DHAVE_CONFIG_H")
        .flag("-DTUKLIB_SYMBOL_PREFIX=lzma_")
        .include("config")
        .include("source/src/liblzma/api")
        .include("source/src/common")
        .file("source/src/common/tuklib_physmem.c");
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    for part in PARTS {
        library = library.include(format!("source/src/liblzma/{part}"));
        let all = fs::read_dir(Path::new(&root).join("source/src/liblzma").join(part)).unwrap();
        let mut files: Vec<_> = all.map(|file| file.unwrap().path()).collect();
        files.retain(|path| path.extension().is_some_and(|e| e == "c"));
        files.sort();
        for file in files {
            library = library.file(file);
        }
    }
    library.compile("lzma");
}
