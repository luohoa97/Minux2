use build_c::{Library, clang};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(without_c)");
    let is_here = std::env::var("CARGO_CFG_TARGET_OS").unwrap() != "none";
    // `cargo xtask` uses this crate too, and it's what downloads Clang. So the first time, it
    // has to do without.
    let compiler = clang::tool("clang");
    if is_here && !compiler.exists() {
        println!("cargo:rerun-if-env-changed={}", clang::VARIABLE);
        println!("cargo:rerun-if-changed={}", compiler.display());
        println!("cargo:rustc-cfg=without_c");
        return;
    }
    let mut library = Library::new();
    // Tests run on the computer that builds this, where programs can be anywhere in memory.
    if is_here {
        library = library.flag("-fPIC");
    }
    library.file("src/sha256.c").compile("shani");
}
