//! Builds fish. It's written in Rust and uses its standard library, which finds a C library
//! with the names and types of musl here.

use crate::{Result, built, check, download, root, sysroot};
use build_c::clang::tool;
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

const VERSION: &str = "4.10.0";
const SHA256: &str = "bb9e3147840f6160f0e45c495981ae78409e699df1f99df81f93f0b408482e98";

const TARGET: &str = "x86_64-unknown-linux-musl";

/// Builds `fish`, and puts it beside our own programs. The library must be built already.
pub fn build() -> Result<()> {
    let target = root().join("target");
    let source = source(&target)?;
    let library = sysroot::library()?;
    let script = root().join("user/user.ld");
    // Cargo doesn't know what the linker reads.
    let mut hash = Sha256::new();
    hash.update(fs::read(library.join("libc.a"))?);
    hash.update(fs::read(&script)?);
    let hash = format!("{:x}", hash.finalize());

    let compiler = tool("clang");
    let own = output(Command::new(&compiler).arg("-print-file-name=include"))?;
    let headers = root().join("user/libc-shim/include");
    let flags = format!(
        "-nostdinc -isystem {} -isystem {} -march=x86-64 -fno-pic -fno-pie \
         -fno-stack-protector -mlong-double-64 -fcf-protection=none -U_FORTIFY_SOURCE",
        headers.display(),
        own.trim(),
    );
    check(
        Command::new(env!("CARGO"))
            .current_dir(&source)
            .args(["rustc", "--quiet", "--release", "--locked", "--bin", "fish"])
            // Manuals need Sphinx, and translations need gettext.
            .args(["--no-default-features", "--target", TARGET])
            .args(["--", &format!("-Cmetadata={hash}")])
            .arg(format!("-Clink-arg=-L{}", library.display()))
            .arg(format!("-Clink-arg=-T{}", script.display()))
            .args(["-Clink-arg=--strip-all", "-Clink-self-contained=no"])
            // Its build script looks for this, and not for the option.
            .env("CARGO_TARGET_DIR", target.join("fish"))
            .env("CC_x86_64_unknown_linux_musl", compiler)
            .env("AR_x86_64_unknown_linux_musl", tool("llvm-ar"))
            .env("CFLAGS_x86_64_unknown_linux_musl", flags)
            .env("CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER", "rust-lld")
            .env(
                "CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_RUSTFLAGS",
                "-Clinker-flavor=ld.lld -Crelocation-model=static --cfg=minux \
                 --check-cfg=cfg(minux)",
            )
            .env("CARGO_PROFILE_RELEASE_LTO", "false")
            .env("CARGO_PROFILE_RELEASE_OPT_LEVEL", "2")
            .env("CARGO_PROFILE_RELEASE_PANIC", "abort")
            // The flags of whoever builds this are for something else.
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS"),
    )?;
    let program = target.join("fish").join(TARGET).join("release/fish");
    let contents = fs::read(program)?;
    // The same time stays if nothing changed, so that images don't get made again.
    if fs::read(built("fish")).ok().as_ref() != Some(&contents) {
        fs::write(built("fish"), contents)?;
    }
    Ok(())
}

/// Downloads the pinned release once, and changes what `minux.patch` says.
fn source(target: &Path) -> Result<PathBuf> {
    let patch = root().join("user/fish/minux.patch");
    let hash = format!("{:x}", Sha256::digest(fs::read(&patch)?));
    let dir = target.join(format!("fish-{VERSION}-{}", &hash[..8]));
    let source = dir.join(format!("fish-{VERSION}"));
    let done = dir.join("patched");
    if done.exists() {
        return Ok(source);
    }
    println!("Downloading fish {VERSION}, about 3 MB");
    download(
        &dir,
        &format!(
            "https://github.com/fish-shell/fish-shell/releases/download/{VERSION}/fish-{VERSION}.tar.xz"
        ),
        SHA256,
    )?;
    check(
        Command::new("git")
            .current_dir(&source)
            .arg("apply")
            .arg(&patch)
            // It would take the paths as those of our repository.
            .env("GIT_CEILING_DIRECTORIES", &dir),
    )?;
    fs::write(done, "")?;
    Ok(source)
}

pub fn output(command: &mut Command) -> Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command.output().map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        return Err(format!("{program} failed: {}", output.status).into());
    }
    Ok(String::from_utf8(output.stdout)?)
}
