use build_c::Library;
use std::{env, fs, path::Path};

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    // The glue has its own around Doom's.
    println!("cargo:rustc-link-arg-bins=--wrap=G_BuildTiccmd");

    // `glue` comes first: it replaces some headers.
    let mut library = Library::new()
        .flag("-DNORMALUNIX")
        .flag("-DLINUX")
        .flag("-DFEATURE_SOUND")
        .include("glue")
        .include("source");
    for part in ["source", "glue"] {
        let all = fs::read_dir(Path::new(&dir).join(part)).unwrap();
        let mut files: Vec<_> = all.map(|file| file.unwrap().path()).collect();
        files.retain(|path| path.extension().is_some_and(|e| e == "c"));
        files.sort();
        for file in files {
            library = library.file(file);
        }
    }
    library.compile("doom");
}
