use build_c::Library;

fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    Library::new()
        .flag("-Wall")
        .flag("-Werror")
        // Clang builds for Linux's ABI, but what the tests leave out on Linux
        // has to run here.
        .flag("-U__linux__")
        // Otherwise the compiler works out the results itself.
        .flag("-fno-builtin")
        // Some tests change how it rounds.
        .flag("-frounding-math")
        .uses("cairo")
        .uses("fribidi")
        .uses("glib")
        .uses("expat")
        .uses("fontconfig")
        .uses("harfbuzz")
        .uses("freetype")
        .uses("mbedtls")
        .uses("pango")
        .uses("pixman")
        .uses("wayland")
        .uses("xkbcommon")
        .uses("xml")
        .uses("zlib")
        .file("c/desktop.c")
        .file("c/drawing.c")
        .file("c/files.c")
        .file("c/fonts.c")
        .file("c/general.c")
        .file("c/internet.c")
        .file("c/keyboard.c")
        .file("c/layout.c")
        .file("c/library.c")
        .file("c/lazy.c")
        .file("c/buffers.c")
        .file("c/memory.c")
        .file("c/rights.c")
        .file("c/pictures.c")
        .file("c/programs.c")
        .file("c/text.c")
        .file("c/threads.c")
        .file("c/waiting.c")
        .file("c/wayland.c")
        .compile("ctests");
}
