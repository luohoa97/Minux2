use build_c::Library;
use std::env;

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    println!("cargo:rerun-if-changed=files");

    let mut library = Library::new()
        .flag("-std=gnu23")
        .flag("-D_GNU_SOURCE")
        // Nothing here loads libraries later.
        .flag("-DFF_DISABLE_DLOPEN=1")
        .flag("-DFF_HAVE_PIPE2")
        .flag("-DFF_ENABLE_WCWIDTH=1")
        // The managers for packages that it doesn't look for. Minux has none of them.
        .flag("-DFF_PACKAGES_DISABLE_LIST=0")
        .include("glue")
        .include("generated")
        .include("source/src")
        .file("glue/minux.c")
        .file_with("source/src/fastfetch.c", &["-Dmain=fastfetch_main"]);
    for file in include_str!("files").lines() {
        if file != "src/fastfetch.c" {
            library = library.file(format!("source/{file}"));
        }
    }
    library.compile("fastfetch");
}
