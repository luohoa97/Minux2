use build_c::{Library, export_headers};
use std::{env, fs, path::Path};

const PARTS: &[&str] = &["", "curlx", "vauth", "vdns", "vquic", "vssh", "vtls"];

fn main() {
    export_headers(&["source/include"]);
    let mut library = Library::new()
        .flag("-DHAVE_CONFIG_H")
        .flag("-DBUILDING_LIBCURL")
        .flag("-DCURL_STATICLIB")
        // The same as in Mbed TLS itself, because they change what is in its structs.
        .flag("-DMBEDTLS_CONFIG_FILE=\"minux_config.h\"")
        .flag("-DTF_PSA_CRYPTO_CONFIG_FILE=\"minux_crypto_config.h\"")
        .include("config")
        .include("source/include")
        .include("source/lib")
        .uses("mbedtls")
        .uses("zlib");
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    for part in PARTS {
        let all = fs::read_dir(Path::new(&root).join("source/lib").join(part)).unwrap();
        let mut files: Vec<_> = all.map(|file| file.unwrap().path()).collect();
        files.retain(|path| path.extension().is_some_and(|e| e == "c"));
        files.sort();
        // What the configuration leaves out compiles to nothing.
        for file in files {
            library = library.file(file);
        }
    }
    library.compile("curl");
    build_command();
}

/// The command. Its `main` has another name, because other programs link this too.
fn build_command() {
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    println!("cargo:rustc-link-arg-bins=-T{root}/../user.ld");
    // A section the script leaves out would end up outside the ranges it marks.
    println!("cargo:rustc-link-arg-bins=--orphan-handling=error");
    println!("cargo:rerun-if-changed=../user.ld");
    let mut command = Library::new()
        .flag("-DHAVE_CONFIG_H")
        .flag("-DCURL_STATICLIB")
        .flag("-Dmain=curl_main")
        .include("config")
        .include("source/include")
        .include("source/lib")
        .include("source/src");
    for part in ["", "toolx"] {
        let all = fs::read_dir(Path::new(&root).join("source/src").join(part)).unwrap();
        let mut files: Vec<_> = all.map(|file| file.unwrap().path()).collect();
        files.retain(|path| path.extension().is_some_and(|e| e == "c"));
        // Only for making others.
        files.retain(|path| !path.ends_with("curlinfo.c"));
        files.sort();
        for file in files {
            command = command.file(file);
        }
    }
    command.compile("curl_command");
}
