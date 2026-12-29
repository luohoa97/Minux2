use build_c::{Library, export_headers};

/// The same files as in its own `meson.build`.
const FILES: &[&str] = &[
    "src/compose/parser",
    "src/compose/paths",
    "src/compose/state",
    "src/compose/table",
    "src/xkbcomp/action",
    "src/xkbcomp/ast-build",
    "src/xkbcomp/compat",
    "src/xkbcomp/expr",
    "src/xkbcomp/include",
    "src/xkbcomp/keycodes",
    "src/xkbcomp/keymap",
    "src/xkbcomp/keymap-dump",
    "src/xkbcomp/keywords",
    "src/xkbcomp/rules",
    "src/xkbcomp/scanner",
    "src/xkbcomp/symbols",
    "src/xkbcomp/types",
    "src/xkbcomp/vmod",
    "src/xkbcomp/xkbcomp",
    "src/atom",
    "src/context",
    "src/context-priv",
    "src/keysym",
    "src/keysym-case-mappings",
    "src/keysym-utf",
    "src/keymap",
    "src/keymap-compare",
    "src/keymap-priv",
    "src/rmlvo",
    "src/scanner-utils",
    "src/state",
    "src/text",
    "src/utf8",
    "src/utf8-decoding",
    "src/utils",
    "src/utils-paths",
];

fn main() {
    export_headers(&["source/include"]);
    let mut library = Library::new()
        .flag("-w")
        // Every file expects it to be there already.
        .flag("-include")
        .flag("config.h")
        .include("config")
        .include("source/include")
        .include("source/src")
        .include("source/src/xkbcomp")
        .include("source");
    for file in FILES {
        library = library.file(format!("source/{file}.c"));
    }
    library.file("config/parser.c").compile("xkbcommon");
}
