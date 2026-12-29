use build_c::Library;
use std::env;

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");

    Library::new()
        .uses("weston-toolkit")
        .uses("cairo")
        .uses("pixman")
        .uses("wayland")
        .uses("xkbcommon")
        .file_with(
            "../weston/source/clients/terminal.c",
            &[
                "-Dmain=terminal_main",
                "-Dinput_receive_selection_data_to_fd=minux_paste",
                "-Dwindow_set_minimized=minux_keep_window",
                "-Dinput_receive_drag_data_to_fd=minux_paste",
            ],
        )
        .file("src/paste.c")
        .compile("weston-terminal");
}
