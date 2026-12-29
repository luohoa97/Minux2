use build_c::{Library, export_headers};
use std::fs;
use std::path::PathBuf;

fn c_files(directory: &str) -> Vec<PathBuf> {
    let mut files: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.extension().is_some_and(|end| end == "c"))
        .collect();
    files.sort();
    files
}

fn main() {
    export_headers(&["source", "config"]);
    let mut library = Library::new()
        .flag("-DHAVE_CONFIG_H")
        .flag("-DG_LOG_DOMAIN=\"Pango\"")
        .flag("-DG_LOG_USE_STRUCTURED=1")
        .flag("-DPANGO_COMPILATION")
        .flag("-DSYSCONFDIR=\"/etc\"")
        .flag("-DLIBDIR=\"/usr/lib\"")
        .include("src")
        .include("config")
        .include("config/pango")
        .include("source")
        .include("source/pango")
        .uses("cairo")
        .uses("fontconfig")
        .uses("freetype")
        .uses("fribidi")
        .uses("glib")
        .uses("harfbuzz")
        .file("src/jobs.c")
        .file("config/pango/pango-enum-types.c");
    for file in c_files("source/pango")
        .into_iter()
        .chain(c_files("source/pango/json"))
    {
        let name = file.file_name().unwrap().to_str().unwrap();
        // break.c and pango-emoji.c include these.
        if name.starts_with("break-") || name == "emoji_presentation_scanner.c" {
            continue;
        }
        // This one starts a thread to look for fonts, see src/jobs.h.
        let flags: &[&str] = match name {
            "pangofc-fontmap.c" => &["-include", "jobs.h"],
            _ => &[],
        };
        library = library.file_with(&file, flags);
    }
    library.compile("pango");
}
