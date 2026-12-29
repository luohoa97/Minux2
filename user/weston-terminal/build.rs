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
                // It rounds up here and again later, so letters came out too far apart.
                "-Dhowmany(all,count)=((double)(all)/(count))",
                "-Dwindow_set_minimized=minux_keep_window",
                "-Dwindow_show_menu=minux_show_menu",
                "-Dwindow_get_title=minux_no_title",
            ],
        )
        .file("src/colors.c")
        .file("src/menu.c")
        .file("src/title.c")
        .compile("weston-terminal");
}
