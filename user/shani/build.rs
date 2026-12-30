use build_c::{Library, clang};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_c)");
    let mut library = Library::new();
    // On the computer that builds this, programs can be anywhere in memory.
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() != "none" {
        // `cargo xtask` uses this crate too, and is what downloads Clang.
        let clang = clang::tool("clang");
        if !clang.exists() {
            println!("cargo:rerun-if-changed={}", clang.display());
            println!("cargo:rerun-if-env-changed={}", clang::VARIABLE);
            return;
        }
        library = library.flag("-fPIC");
    }
    println!("cargo:rustc-cfg=has_c");
    library.file("src/sha256.c").compile("shani");
}
