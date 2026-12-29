use build_c::{Library, export_headers};
use std::{env, fs, path::Path};

fn main() {
    export_headers(&["config", "source/libarchive", "source/libarchive_fe"]);
    let mut library = Library::new()
        .flag("-DHAVE_CONFIG_H")
        .include("config")
        .include("source/libarchive")
        .uses("lzma")
        .uses("zlib");
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    for part in ["libarchive", "libarchive_fe"] {
        let all = fs::read_dir(Path::new(&root).join("source").join(part)).unwrap();
        let mut files: Vec<_> = all.map(|file| file.unwrap().path()).collect();
        files.retain(|path| path.extension().is_some_and(|e| e == "c"));
        files.sort();
        for file in files {
            library = library.file(file);
        }
    }
    library.compile("archive");
}
