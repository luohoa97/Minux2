use build_c::{Library, export_headers};
use std::fs;

/// From Weston's own code, which is next to this crate.
const FILES: &[&str] = &[
    "clients/window",
    "shared/cairo-util",
    "shared/config-parser",
    "shared/file-util",
    "shared/frame",
    "shared/hash",
    "shared/image-loader",
    "shared/matrix",
    "shared/option-parser",
    "shared/os-compatibility",
    "shared/process-util",
];

fn main() {
    let headers = [
        "config/generated",
        "other",
        "../weston/config",
        "../weston/other",
        "../weston/source",
        "../weston/source/include",
        "../weston/source/shared",
    ];
    export_headers(&headers);
    let mut library = Library::new();
    for dir in headers {
        library = library.include(dir);
    }
    library = library
        .uses("cairo")
        .uses("pixman")
        .uses("png")
        .uses("wayland")
        .uses("xkbcommon")
        .file("src/glue.c");
    for file in FILES {
        library = library.file(format!("../weston/source/{file}.c"));
    }
    // The compositor's crate has the code of all protocols. Only the headers differ.
    let mut headers: Vec<_> = fs::read_dir("config/generated")
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    headers.sort();
    for header in headers {
        let name = header.strip_suffix("-client-protocol.h").unwrap();
        library = library.file(format!("../weston/config/generated/{name}-protocol.c"));
    }
    library.compile("weston-toolkit");
}
