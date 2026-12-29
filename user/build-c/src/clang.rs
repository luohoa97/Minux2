//! The one Clang that builds all C code, so that programs come out the same everywhere.
//! `cargo xtask` downloads it.

use std::{
    env,
    path::{Path, PathBuf},
};

/// A build of LLVM for Linux that is much smaller than LLVM's own. It's made for writing
/// Windows programs, but its Clang can do ours too. Only the headers of its C++ library
/// are used too.
pub const RELEASE: &str = "20261215";
pub const LLVM_VERSION: &str = "23.1.8";
pub const SHA256: &str = "7f4e94c4c3a22644d55d161c15c3c0cb4aae2373a83af87e460bb8c0af7058be";

/// Overrides where Clang is, for computers that the download isn't for, or to try another.
pub const VARIABLE: &str = "MINUX_LLVM";

/// The name of the download, and of the directory in it.
pub fn name() -> String {
    format!("llvm-mingw-{RELEASE}-ucrt-ubuntu-22.04-x86_64")
}

/// Where the download goes, in `target/`.
pub fn download_directory() -> PathBuf {
    // Next to this crate, wherever that is checked out.
    Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../target/llvm-{LLVM_VERSION}"))
}

/// The path of `clang`, `llvm-ar` or another program of LLVM.
pub fn tool(name: &str) -> PathBuf {
    llvm().join("bin").join(name)
}

/// The headers of LLVM's C++ library, libc++. They're the same for every system, except for
/// `__config_site`.
pub fn cpp_headers() -> PathBuf {
    let downloaded = llvm().join("generic-w64-mingw32/include/c++/v1");
    if downloaded.is_dir() {
        return downloaded;
    }
    llvm().join("include/c++/v1")
}

fn llvm() -> PathBuf {
    env::var_os(VARIABLE).map_or_else(|| download_directory().join(name()), PathBuf::from)
}
