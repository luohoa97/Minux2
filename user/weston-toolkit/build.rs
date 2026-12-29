use build_c::{Library, export_headers};
use std::fs;

/// From Weston's own code, which is next to this crate.
const FILES: &[&str] = &[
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
        .uses("xkbcommon");
    for file in FILES {
        let path = format!("../weston/source/{file}.c");
        library = library.file(path);
    }
    // This one includes Weston's.
    library = library.file("src/window.c").file("src/buttons.c");
    // The compositor's crate has the code of all protocols. Only the headers differ.
    let mut headers: Vec<_> = fs::read_dir("config/generated")
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    headers.sort();
    for header in headers {
        let name = header.strip_suffix("-client-protocol.h").unwrap();
        let owner = match name {
            // Weston doesn't have this one.
            "xdg-decoration-unstable-v1" => "wlroots",
            _ => "weston",
        };
        library = library.file(format!("../{owner}/config/generated/{name}-protocol.c"));
    }
    library.compile("weston-toolkit");
}
