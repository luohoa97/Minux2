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
        // Otherwise the compiler works out the results itself.
        .flag("-fno-builtin")
        .uses("pixman")
        .file("c/library.c")
        .file("c/pictures.c")
        .compile("ctests");
}
