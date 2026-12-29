use build_c::{Library, export_headers};

/// The same files as in Pixman's own `meson.build`.
const FILES: &[&str] = &[
    "pixman-access-accessors",
    "pixman-access",
    "pixman-arm",
    "pixman-bits-image",
    "pixman-combine-float",
    "pixman-combine32",
    "pixman-conical-gradient",
    "pixman-edge-accessors",
    "pixman-edge",
    "pixman-fast-path",
    "pixman-filter",
    "pixman-general",
    "pixman-glyph",
    "pixman-gradient-walker",
    "pixman-image",
    "pixman-implementation",
    "pixman-linear-gradient",
    "pixman-matrix",
    "pixman-mips",
    "pixman-noop",
    "pixman-ppc",
    "pixman-radial-gradient",
    "pixman-region16",
    "pixman-region32",
    "pixman-region64f",
    "pixman-riscv",
    "pixman-solid-fill",
    "pixman-timer",
    "pixman-trap",
    "pixman-utils",
    "pixman-x86",
    "pixman",
];

fn main() {
    // `source` has the headers for programs too.
    export_headers(&["source", "config"]);
    let mut library = Library::new()
        .flag("-w")
        .flag("-DHAVE_CONFIG_H")
        .include("config")
        .include("source");
    for file in FILES {
        library = library.file(format!("source/{file}.c"));
    }
    // It asks the CPU before it uses these.
    library
        .file_with("source/pixman-sse2.c", &["-msse2"])
        .file_with("source/pixman-ssse3.c", &["-mssse3"])
        .compile("pixman");
}
