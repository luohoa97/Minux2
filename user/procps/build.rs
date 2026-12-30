use build_c::Library;
use std::{env, fs, path::Path};

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");

    // `glue` has what only procps wants from the headers.
    let mut library = Library::new()
        .flag("-include")
        .flag(&format!("{dir}/glue/glue.h"))
        .flag("-DHAVE_STDIO_EXT_H")
        // It does these on purpose.
        .flag("-Wno-string-plus-int")
        .flag("-Wno-invalid-source-encoding")
        .flag("-Wno-implicit-const-int-float-conversion")
        .flag("-Wno-default-const-init-field-unsafe")
        .flag("-DLOCALEDIR=\"/usr/share/locale\"")
        .flag("-DSYSCONFDIR=\"/etc\"")
        .include("glue")
        .include("generated")
        .include("source")
        .include("source/library/include")
        .include("source/local")
        .include("source/src")
        .uses("ncurses");
    // All commands are in one program, so each `main` needs a name of its own.
    for (file, name) in [
        ("free.c", "free_main"),
        // This is `pkill`, too, and looks at its name.
        ("pgrep.c", "pgrep_main"),
        ("uptime.c", "uptime_main"),
        ("ps/display.c", "ps_main"),
        ("top/top.c", "top_main"),
    ] {
        let file = Path::new("source/src").join(file);
        library = library.file_with(file, &[&format!("-Dmain={name}")]);
    }
    for file in ["fileutils", "signals", "strutils", "units"] {
        library = library.file(format!("source/local/{file}.c"));
    }
    library = library.file("source/src/top/top_nls.c");
    for place in ["library", "src/ps"] {
        let all = fs::read_dir(Path::new(&dir).join("source").join(place)).unwrap();
        let mut files: Vec<_> = all.map(|file| file.unwrap().path()).collect();
        // `display.c` has the `main` of ps, which is built above. Only a build for debugging
        // has `stacktrace.c`.
        files.retain(|path| {
            path.extension().is_some_and(|e| e == "c")
                && !path.ends_with("display.c")
                && !path.ends_with("stacktrace.c")
        });
        files.sort();
        for file in files {
            library = library.file(file);
        }
    }
    library.compile("procps");
}
