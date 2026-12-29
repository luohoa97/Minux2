//! Everything that a compiler needs to build ordinary C programs for Minux: headers, the
//! C library and settings, in one directory. It can be copied to anywhere.

use crate::{Result, TARGET, check, root};
use std::{fs, io, path::Path, path::PathBuf, process::Command};

/// Libraries that programs ask for because they are separate on other systems. Here, all
/// of it is in `libc.a`.
const PARTS: &[&str] = &["m", "pthread", "rt", "dl", "util"];

/// Makes `target/sysroot`, and returns its path.
pub fn make() -> Result<PathBuf> {
    let target = root().join("target");
    check(
        Command::new(env!("CARGO"))
            .current_dir(root())
            .args(["rustc", "--quiet", "--release", "--target", TARGET])
            .arg("--target-dir")
            .arg(&target)
            .args(["--package", "libc-archive"])
            .env(
                "CARGO_TARGET_X86_64_UNKNOWN_NONE_RUSTFLAGS",
                "-Crelocation-model=static",
            ),
    )?;
    let sysroot = target.join("sysroot");
    if sysroot.exists() {
        fs::remove_dir_all(&sysroot)?;
    }
    copy(&root().join("sysroot"), &sysroot)?;
    copy(
        &root().join("user/libc-shim/include"),
        &sysroot.join("include"),
    )?;
    let library = sysroot.join("lib");
    fs::create_dir_all(&library)?;
    fs::copy(
        target.join(TARGET).join("release/libminux_c.a"),
        library.join("libc.a"),
    )?;
    fs::copy(root().join("user/user.ld"), library.join("minux.ld"))?;
    for part in PARTS {
        // An archive without files.
        fs::write(library.join(format!("lib{part}.a")), "!<arch>\n")?;
    }
    // Meson has no way to say "next to this file".
    let meson = sysroot.join("share/meson/minux.ini");
    let settings = fs::read_to_string(&meson)?;
    let path = sysroot.to_str().ok_or("the path isn't UTF-8")?;
    fs::write(&meson, settings.replace("@SYSROOT@", path))?;
    Ok(sysroot)
}

fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let to = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

/// Builds the program in `examples/c/` as people would, in a directory of its own, and
/// returns where it is.
pub fn example() -> Result<PathBuf> {
    let sysroot = make()?;
    let place = root().join("target/example-c");
    if place.exists() {
        fs::remove_dir_all(&place)?;
    }
    copy(&root().join("examples/c"), &place)?;
    let settings = sysroot.join("etc/x86_64-unknown-minux.cfg");
    let compiler = format!("CC=clang --config={}", settings.display());
    check(
        Command::new("make")
            .current_dir(&place)
            .args(["--silent", &compiler]),
    )?;
    Ok(place.join("hello"))
}
