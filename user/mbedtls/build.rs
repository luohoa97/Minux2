use build_c::{Library, export_headers};
use std::{env, fs, path::Path};

/// Only those who build Mbed TLS itself may look into these.
const PRIVATE: &[&str] = &[
    "source/library",
    "source/tf-psa-crypto/core",
    "source/tf-psa-crypto/dispatch",
    "source/tf-psa-crypto/platform",
    "source/tf-psa-crypto/utilities",
    "source/tf-psa-crypto/extras",
    "source/tf-psa-crypto/drivers/builtin/src",
];

fn main() {
    // `include` is ours.
    let headers = [
        "include",
        "config",
        "source/include",
        "source/tf-psa-crypto/include",
        "source/tf-psa-crypto/drivers/builtin/include",
    ];
    export_headers(&headers);
    let mut library = Library::new()
        .flag("-DMBEDTLS_CONFIG_FILE=\"minux_config.h\"")
        .flag("-DTF_PSA_CRYPTO_CONFIG_FILE=\"minux_crypto_config.h\"");
    for dir in headers.iter().chain(PRIVATE) {
        library = library.include(dir);
    }
    library = library.file("glue/tls.c");
    let root = env::var("CARGO_MANIFEST_DIR").unwrap();
    for dir in PRIVATE {
        let all = fs::read_dir(Path::new(&root).join(dir)).unwrap();
        let mut files: Vec<_> = all.map(|file| file.unwrap().path()).collect();
        files.retain(|path| path.extension().is_some_and(|e| e == "c"));
        files.sort();
        // What the configuration leaves out compiles to nothing.
        for file in files {
            library = library.file(file);
        }
    }
    library.compile("mbedtls");
}
