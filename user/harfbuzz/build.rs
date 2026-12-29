use build_c::{Library, export_headers};

fn main() {
    export_headers(&["source"]);
    Library::new()
        .flag("-DHAVE_FREETYPE=1")
        .flag("-DHAVE_PTHREAD=1")
        // A program is handed its fonts, and mapping them saves nothing here.
        .flag("-DHB_NO_MMAP")
        // So it needs nothing from a C++ library but headers.
        .flag("-fno-exceptions")
        .flag("-fno-rtti")
        .flag("-fno-threadsafe-statics")
        .uses("freetype")
        // All of it in one file.
        .file("source/harfbuzz.cc")
        .compile("harfbuzz");
}
