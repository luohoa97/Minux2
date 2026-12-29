use build_c::{Library, export_headers};
use std::fs;

fn main() {
    export_headers(&["source/include", "config"]);
    let mut library = Library::new()
        .include("config")
        .include("source/include")
        .include("source");
    let mut files: Vec<_> = fs::read_dir("source")
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "c"))
        .collect();
    files.sort();
    for file in files {
        library = library.file(file);
    }
    library.compile("xml");
}
