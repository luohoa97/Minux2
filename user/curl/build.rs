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
}
