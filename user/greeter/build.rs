fn main() {
    let dir = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    // The half that is written in Blood. `cargo xtask` builds it first.
    println!("cargo:rerun-if-env-changed=MINUX_BLOOD_LIBRARY");
    if let Ok(library) = std::env::var("MINUX_BLOOD_LIBRARY") {
        println!("cargo:rerun-if-changed={library}");
        println!("cargo:rustc-link-arg-bins={library}");
    }
}
