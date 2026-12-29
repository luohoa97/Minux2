use build_c::Library;
use std::env;

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");

    Library::new()
        .include("config/generated")
        .uses("weston-toolkit")
        .uses("cairo")
        .uses("pixman")
        .uses("wayland")
        .uses("xkbcommon")
        .file_with(
            // Includes Weston's `desktop-shell.c`.
            "src/ready.c",
            &["-Dmain=desktop_shell_main", "-Dfork=vfork"],
        )
        // The compositor's crate has the code of all protocols.
        .file("../weston/config/generated/weston-desktop-shell-protocol.c")
        .compile("weston-panel");
}
