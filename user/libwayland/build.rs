use build_c::{Library, export_headers};

const FILES: &[&str] = &[
    "source/egl/wayland-egl.c",
    "source/src/connection.c",
    "source/src/event-loop.c",
    "source/src/wayland-client.c",
    "source/src/wayland-os.c",
    "source/src/wayland-server.c",
    "source/src/wayland-shm.c",
    "source/src/wayland-util.c",
    "config/generated/wayland-protocol.c",
];

fn main() {
    export_headers(&[
        "source/src",
        "source/cursor",
        "source/egl",
        "config/generated",
    ]);
    let library = Library::new()
        .include("source/src")
        // They look for `../config.h` from here.
        .include("config/generated")
        .include("config");
    let library = FILES
        .iter()
        .fold(library, |library, file| library.file(file));
    // For programs with a mouse pointer. Weston's own programs have functions with the same
    // names as some of these, which Linux keeps apart because this is a library of its own.
    let library = ["os-compatibility", "wayland-cursor", "xcursor"]
        .iter()
        .fold(library, |library, name| {
            library.file_with(
                format!("source/cursor/{name}.c"),
                &[
                    "-DICONDIR=\"/usr/share/icons\"",
                    "-Dos_create_anonymous_file=wl_cursor_create_anonymous_file",
                    "-Dos_resize_anonymous_file=wl_cursor_resize_anonymous_file",
                ],
            )
        });
    library
        .include("source/egl")
        .file("source/egl/wayland-egl.c")
        .compile("wayland");
}
