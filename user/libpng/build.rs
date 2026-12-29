use build_c::{Library, export_headers};

/// All of it. Without assembly, for which it would need more of a C library.
const FILES: &[&str] = &[
    "png", "pngerror", "pngget", "pngmem", "pngpread", "pngread", "pngrio", "pngrtran", "pngrutil",
    "pngset", "pngtrans", "pngwio", "pngwrite", "pngwtran", "pngwutil",
];

fn main() {
    // `config` has the settings that come with it.
    export_headers(&["source", "config"]);
    let mut library = Library::new()
        .flag("-DPNG_INTEL_SSE_OPT=0")
        .include("config")
        .include("source")
        .uses("zlib");
    for file in FILES {
        library = library.file(format!("source/{file}.c"));
    }
    library.compile("png");
}
