use build_c::Library;
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");

    let mut library = Library::new()
        .flag("-DLABWC_VERSION=\"0.20.3\"")
        .flag("-DWLR_USE_UNSTABLE")
        .include("config")
        .include("other")
        .include("../ask-permission")
        .include("../ask-permission/protocol")
        .include("source/include");
    for name in [
        "cairo",
        "drm",
        "glib",
        "harfbuzz",
        "pango",
        "png",
        "pixman",
        "fribidi",
        "fontconfig",
        "freetype",
        "wayland",
        "wlroots",
        "xkbcommon",
        "xml",
    ] {
        library = library.uses(name);
    }
    for file in sources(Path::new("source/src")) {
        let flags: &[&str] = match file.file_name().and_then(|name| name.to_str()) {
            Some("main.c") => &["-Dmain=labwc_main"],
            // These are in `src/glue.c`, and say why.
            Some("spawn.c") => &["-Dspawn_async_no_shell=labwc_spawn_async"],
            Some("server.c") => &["-Dwl_display_set_global_filter=minux_set_global_filter"],
            _ => &[],
        };
        library = library.file_with(file, flags);
    }
    library
        .file("src/glue.c")
        .file("src/prompt.c")
        .file("../ask-permission/shared/blur.c")
        .file("../ask-permission/protocol/minux-prompt-v1-protocol.c")
        .compile("labwc");
}

/// Every C file in there, always in the same order.
fn sources(directory: &Path) -> Vec<PathBuf> {
    let mut all = Vec::new();
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.extend(sources(&path));
        } else if path.extension().is_some_and(|e| e == "c") {
            all.push(path);
        }
    }
    all.sort();
    all
}
