use build_c::{Library, export_headers};

/// What its own build puts in the library, without what is only for its bus and tests.
const FILES: &[&str] = &[
    "address",
    "auth",
    "bus",
    "connection",
    "credentials",
    "dataslot",
    "errors",
    "file",
    "file-unix",
    "hash",
    "internals",
    "keyring",
    "list",
    "marshal-basic",
    "marshal-byteswap",
    "marshal-header",
    "marshal-recursive",
    "marshal-validate",
    "memory",
    "mempool",
    "message",
    "misc",
    "nonce",
    "object-tree",
    "pending-call",
    "pipe",
    "pipe-unix",
    "resources",
    "server",
    "server-debug-pipe",
    "server-socket",
    "server-unix",
    "sha",
    "signature",
    "string",
    "syntax",
    "sysdeps",
    "sysdeps-pthread",
    "sysdeps-unix",
    "threads",
    "timeout",
    "transport",
    "transport-socket",
    "transport-unix",
    "userdb",
    "uuidgen",
    "watch",
];

fn main() {
    export_headers(&["source", "config"]);
    let library = Library::new()
        .include("config")
        .include("source")
        .flag("-DDBUS_COMPILATION");
    FILES
        .iter()
        .fold(library, |library, name| {
            library.file(format!("source/dbus/dbus-{name}.c"))
        })
        .compile("dbus-1");
}
