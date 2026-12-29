use build_c::Library;
use std::{env, fs, path::Path};

fn main() {
    let dir = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{dir}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");

    // Only for access lists, SELinux and a file to write JSON to, which Minux doesn't have.
    let mut library = Library::new().flag("-U__linux__");
    let source = Path::new(&dir).join("source");
    let all = fs::read_dir(source).unwrap();
    let mut files: Vec<_> = all.map(|file| file.unwrap().path()).collect();
    files.retain(|path| path.extension().is_some_and(|e| e == "c"));
    files.sort();
    for file in files {
        library = library.file(file);
    }
    library.compile("tree");
}
