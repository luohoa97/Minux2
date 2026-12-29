use build_c::Library;
use std::{env, fs};

/// What is built of Weston, by directory. It leaves out what needs Cairo or Linux.
const FILES: &[(&str, &[&str])] = &[
    (
        "libweston",
        &[
            "alpha-modifier",
            "animation",
            "auth",
            "bindings",
            "clipboard",
            "color",
            "color-properties",
            "color-management",
            "color-representation",
            "color-noop",
            "color-operations",
            "color-profile-param-builder",
            "compositor",
            "content-protection",
            "commit-timing",
            "data-device",
            "drm-formats",
            "fifo",
            "id-number-allocator",
            "input",
            "linux-dmabuf",
            "linux-explicit-synchronization",
            "linux-sync-file",
            "log",
            "noop-renderer",
            "output-capture",
            "pixel-formats",
            "pixman-renderer",
            "plugin-registry",
            "surface-state",
            "timeline",
            "touch-calibration",
            "vertex-clipping",
            "weston-log-wayland",
            "weston-log-file",
            "weston-log-flight-rec",
            "weston-log",
            "weston-direct-display",
        ],
    ),
    (
        "libweston/renderer-gl",
        &[
            "egl-glue",
            "gl-renderer",
            "gl-shader-config-color-transformation",
            "gl-shaders",
            "gl-utils",
        ],
    ),
    (
        "libweston/desktop",
        &[
            "libweston-desktop",
            "client",
            "seat",
            "surface",
            "xwayland",
            "xdg-shell",
        ],
    ),
    ("libweston/shell-utils", &["shell-utils"]),
    (
        "shared",
        &[
            "config-parser",
            "option-parser",
            "file-util",
            "os-compatibility",
            "process-util",
            "hash",
            "matrix",
        ],
    ),
    (
        "frontend",
        &[
            "main",
            "text-backend",
            "config-helpers",
            "weston-screenshooter",
        ],
    ),
    ("desktop-shell", &["shell", "input-panel"]),
];

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");

    let mut library = Library::new()
        .include("config")
        .include("config/generated")
        .include("other")
        .include("source")
        .include("source/include")
        .include("source/libweston")
        .include("source/libweston/desktop")
        .include("source/shared")
        .include("source/frontend")
        .include("../ask-permission")
        .include("../ask-permission/protocol")
        .uses("mesa")
        .uses("pixman")
        .uses("wayland")
        .uses("xkbcommon")
        // Other programs with these settings don't use the card.
        .flag("-DENABLE_EGL")
        .flag("-DHAVE_GBM")
        .flag("-Drandom=minux_random")
        .file("src/backend.c")
        .file("src/card.c")
        .file("src/panel.c")
        .file("src/prompt.c")
        .file("../ask-permission/shared/blur.c")
        .file("../ask-permission/protocol/minux-prompt-v1-protocol.c");
    for (dir, files) in FILES {
        for file in *files {
            let flags: &[&str] = match *file {
                // They are in `src/panel.c`, and that says why.
                "shell" => &[
                    "-Dwet_client_start=minux_wait_for_panel",
                    "-Dwl_client_add_destroy_listener=minux_watch_panel",
                    "-Dweston_shell_utils_curtain_create=minux_create_curtain",
                ],
                _ => &[],
            };
            library = library.file_with(format!("source/{dir}/{file}.c"), flags);
        }
    }
    let mut generated: Vec<_> = fs::read_dir("config/generated")
        .unwrap()
        .map(|file| file.unwrap().path())
        .filter(|path| path.extension().is_some_and(|e| e == "c"))
        .collect();
    generated.sort();
    for file in generated {
        library = library.file(file);
    }
    library.compile("weston");
}
