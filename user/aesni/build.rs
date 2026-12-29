//! Compiles one file of Mbed TLS, which works without the rest and without a C library.

use build_c::Library;

const CRYPTO: &str = "../mbedtls/source/tf-psa-crypto";

fn main() {
    let mut library = Library::new()
        .flag("-DTF_PSA_CRYPTO_CONFIG_FILE=\"aesni_config.h\"")
        .include("config");
    for dir in [
        "include",
        "drivers/builtin/include",
        "drivers/builtin/src",
        "core",
        "dispatch",
        "platform",
        "utilities",
    ] {
        library = library.include(format!("{CRYPTO}/{dir}"));
    }
    // Tests run on the computer that builds this, where programs can be anywhere in memory.
    if std::env::var("CARGO_CFG_TARGET_OS").unwrap() != "none" {
        library = library.flag("-fPIC");
    }
    library
        .file(format!("{CRYPTO}/drivers/builtin/src/aesni.c"))
        .compile("aesni");
}
