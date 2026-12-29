use build_c::Library;
use std::env;

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");

    Library::new()
        // Its header `window.h`.
        .include("../weston/source/clients")
        .include("protocol")
        .uses("weston-toolkit")
        .uses("cairo")
        .uses("pixman")
        .uses("wayland")
        .uses("xkbcommon")
        .file("src/window.c")
        .file("protocol/minux-prompt-v1-protocol.c")
        .compile("ask-permission-window");
}
