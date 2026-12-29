use build_c::Library;
use std::env;

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");

    Library::new()
        .uses("mesa")
        .uses("wayland")
        .include("generated")
        // What it shares with Weston itself.
        .include("../weston/source")
        .include("../weston/source/include")
        .include("config")
        .file("source/clients/simple-egl.c")
        .file("../weston/source/shared/matrix.c")
        .file("generated/fractional-scale-v1-protocol.c")
        .file("generated/tearing-control-v1-protocol.c")
        .file("generated/viewporter-protocol.c")
        .file("generated/xdg-shell-protocol.c")
        .compile("weston-simple-egl");
}
