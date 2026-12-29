use build_c::{Library, export_headers};

const FILES: &[&str] = &[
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
    export_headers(&["source/src", "config/generated"]);
    let library = Library::new()
        .flag("-w")
        .include("source/src")
        // They look for `../config.h` from here.
        .include("config/generated")
        .include("config");
    let library = FILES
        .iter()
        .fold(library, |library, file| library.file(file));
    library.compile("wayland");
}
