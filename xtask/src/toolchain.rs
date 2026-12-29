//! Everything that Rust needs to build ordinary programs for Minux: a toolchain for rustup
//! that is the installed one, plus the target `x86_64-unknown-minux` with its standard
//! library. That library is Rust's own, unchanged, on top of our C library.

use crate::{
    Result, check,
    fish::output,
    root,
    sysroot::{self, copy},
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};

pub const TARGET: &str = "x86_64-unknown-minux";

/// Makes `target/toolchain`, and returns its path. The archive with the C library must be
/// built already.
pub fn make() -> Result<PathBuf> {
    let toolchain = root().join("target/toolchain");
    let rust = output(
        Command::new("rustc")
            .args(["--print", "sysroot"])
            .current_dir(root()),
    )?;
    let rust = Path::new(rust.trim());
    let version = output(Command::new("rustc").arg("-vV").current_dir(root()))?;
    let host = version.lines().find_map(|line| line.strip_prefix("host: "));
    let host = host.ok_or("rustc doesn't say what it runs on")?;
    let script = fs::read_to_string(root().join("user/user.ld"))?;
    let target = serde_json::to_string_pretty(&target(&script))?;

    let mut hash = Sha256::new();
    for part in [&version, &target, include_str!("toolchain.rs")] {
        hash.update(part);
    }
    hash.update(rust.as_os_str().as_encoded_bytes());
    let hash = format!("{:x}", hash.finalize());
    let libraries = toolchain.join("lib/rustlib").join(TARGET).join("lib");
    let made_from = toolchain.join("made-from");
    if fs::read_to_string(&made_from).ok().as_ref() != Some(&hash) {
        if toolchain.exists() {
            fs::remove_dir_all(&toolchain)?;
        }
        fs::create_dir_all(&libraries)?;
        let rustlib = toolchain.join("lib/rustlib");
        fs::write(rustlib.join(TARGET).join("target.json"), target)?;
        symlink(rust.join("lib/rustlib").join(host), rustlib.join(host))?;
        compiler(rust, &toolchain, &hash)?;
        standard_library(rust, &toolchain, &libraries)?;
        fs::write(made_from, hash)?;
    }
    // Programs in Rust link to these too.
    let c = sysroot::library()?;
    for name in ["libc.a", "libunwind.a"] {
        fs::copy(c.join(name), libraries.join(name))?;
    }
    Ok(toolchain)
}

/// What rustc has to know about Minux.
///
/// The C library has the names, types and numbers of musl on Linux. Rust's standard library
/// and the crates that call C know those by the system "linux" with "musl", so that's what
/// they see. Code that wants to know better can ask for `target_vendor = "minux"`.
fn target(script: &str) -> serde_json::Value {
    json!({
        "arch": "x86_64",
        "cpu": "x86-64",
        "crt-static-default": true,
        "crt-static-respected": true,
        "data-layout": "e-m:e-p270:32:32-p271:32:32-p272:64:64-i64:64-i128:128-f80:128-n8:16:32:64-S128",
        "dynamic-linking": false,
        "env": "musl",
        "has-thread-local": true,
        "link-script": script,
        "linker": "rust-lld",
        "linker-flavor": "gnu-lld",
        "llvm-target": "x86_64-unknown-linux-musl",
        "max-atomic-width": 64,
        "metadata": {
            "description": "Minux",
            "host_tools": false,
            "std": true,
            "tier": 3
        },
        "os": "linux",
        "panic-strategy": "abort",
        "plt-by-default": false,
        "relocation-model": "static",
        "relro-level": "off",
        "stack-probes": { "kind": "inline" },
        "target-family": ["unix"],
        "target-pointer-width": 64,
        "vendor": "minux"
    })
}

/// Rust only takes targets that it wasn't built with if one asks for unstable things. So
/// `rustc` here is the installed one with that option, but only for this target.
///
/// Cargo compares what `rustc -vV` says to decide whether to build something again. What was
/// built with another standard library can't be used, so the hash is in there too.
fn compiler(rust: &Path, toolchain: &Path, hash: &str) -> Result<()> {
    let programs = toolchain.join("bin");
    fs::create_dir_all(&programs)?;
    let rustc = programs.join("rustc");
    let real = rust.join("bin/rustc");
    let script = format!(
        r#"#!/bin/sh
# Made by `cargo xtask toolchain`.
here=$(dirname "$(dirname "$(readlink -f "$0")")")
if [ "$*" = -vV ]; then
    '{real}' -vV && echo 'minux: {hash}'
    exit
fi
case " $* " in
    *{TARGET}*)
        export RUSTC_BOOTSTRAP=1
        set -- -Zunstable-options "$@" ;;
esac
exec '{real}' --sysroot "$here" "$@"
"#,
        real = real.display()
    );
    fs::write(&rustc, script)?;
    fs::set_permissions(&rustc, fs::Permissions::from_mode(0o755))?;
    symlink(rust.join("bin/cargo"), programs.join("cargo"))?;
    Ok(())
}

/// Builds Rust's standard library from the source that comes with the installed Rust.
fn standard_library(rust: &Path, toolchain: &Path, to: &Path) -> Result<()> {
    let original = rust.join("lib/rustlib/src/rust/library");
    if !original.exists() {
        return Err("Rust's own source is missing. Run: rustup component add rust-src".into());
    }
    println!("Building Rust's standard library for Minux");
    let place = root().join("target/rust-std");
    if place.exists() {
        fs::remove_dir_all(&place)?;
    }
    // Cargo takes its settings from there, and may want to write.
    let source = place.join("library");
    copy(&original, &source)?;
    // Minux has no dynamic libraries, and Cargo would warn about that.
    let manifest = source.join("std/Cargo.toml");
    let settings = fs::read_to_string(&manifest)?;
    fs::write(&manifest, settings.replace("\"dylib\", ", ""))?;
    let built = place.join("target");
    check(
        Command::new(rust.join("bin/cargo"))
            .current_dir(&source)
            .args(["build", "--quiet", "--release", "--locked", "--offline"])
            .args(["--manifest-path", "sysroot/Cargo.toml", "--target", TARGET])
            .args(["--no-default-features", "--features", "backtrace"])
            .env("CARGO_TARGET_DIR", &built)
            .env("RUSTC", toolchain.join("bin/rustc"))
            .env("RUSTC_BOOTSTRAP", "1")
            // So that its crates can't be mixed up with the same ones in a program.
            .env("__CARGO_DEFAULT_LIB_METADATA", "minux")
            .env(
                "RUSTFLAGS",
                "-Zforce-unstable-if-unmarked -Cembed-bitcode=yes",
            )
            .env_remove("CARGO_ENCODED_RUSTFLAGS"),
    )?;
    copy_libraries(&built.join(TARGET).join("release"), to)?;
    fs::remove_dir_all(place)?;
    Ok(())
}

/// Copies the libraries with a hash in their names. Where they are depends on the version
/// of Cargo.
fn copy_libraries(from: &Path, to: &Path) -> Result<()> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name().into_string().unwrap_or_default();
        if entry.file_type()?.is_dir() {
            copy_libraries(&entry.path(), to)?;
        } else if name.contains('-') && name.ends_with(".rlib") {
            fs::copy(entry.path(), to.join(name))?;
        }
    }
    Ok(())
}

/// Cargo with this toolchain, for a program in `source`.
pub fn cargo(toolchain: &Path, source: &Path) -> Command {
    let mut command = Command::new(toolchain.join("bin/cargo"));
    command
        .current_dir(source)
        .env("RUSTC", toolchain.join("bin/rustc"))
        // The flags of whoever builds this are for something else.
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS");
    command
}

/// Builds the program in `examples/rust/` in a directory of its own, and returns where it
/// is.
pub fn example() -> Result<PathBuf> {
    sysroot::archive()?;
    let toolchain = make()?;
    let place = root().join("target/example-rust");
    if place.exists() {
        fs::remove_dir_all(&place)?;
    }
    copy(&root().join("examples/rust"), &place)?;
    check(
        cargo(&toolchain, &place)
            .args(["build", "--quiet", "--release", "--target", TARGET])
            .env("CARGO_TARGET_DIR", place.join("target")),
    )?;
    Ok(place.join("target").join(TARGET).join("release/words"))
}
