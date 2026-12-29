use build_c::{Library, export_headers};

/// The same files as fontconfig's own `meson.build` picks.
const FILES: &[&str] = &[
    "fcatomic",
    "fccache",
    "fccfg",
    "fccharset",
    "fccompat",
    "fcdbg",
    "fcdefault",
    "fcdir",
    "fcformat",
    "fcfreetype",
    "fcfs",
    "fchash",
    "fcinit",
    "fclang",
    "fclist",
    "fcmatch",
    "fcmatrix",
    "fcname",
    "fcobjs",
    "fcpat",
    "fcptrlist",
    "fcrange",
    "fcserialize",
    "fcstat",
    "fcstr",
    "fcweight",
    "fcxml",
    "ftglue",
];

fn main() {
    // `config` has the main header too, because meson makes that one.
    export_headers(&["source", "config"]);
    let mut library = Library::new()
        .flag("-DHAVE_CONFIG_H")
        .include("config")
        .include("config/fc-lang")
        .include("config/src")
        .include("source")
        .include("source/src")
        .uses("freetype")
        .uses("expat");
    for file in FILES {
        library = library.file(format!("source/src/{file}.c"));
    }
    library.compile("fontconfig");
}
