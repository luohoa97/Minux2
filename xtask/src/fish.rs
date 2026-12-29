//! Builds fish, and the archive of our C library that it links to.
//!
//! Fish is written in Rust and uses its standard library, which finds a C library with the
//! names and types of musl here.

use crate::{Result, built, check, download, root};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const VERSION: &str = "4.10.0";
const SHA256: &str = "bb9e3147840f6160f0e45c495981ae78409e699df1f99df81f93f0b408482e98";

const TARGET: &str = "x86_64-unknown-linux-musl";

/// What the archive is called that Cargo makes.
const LIBRARY: &str = "libminux_c.a";

/// Functions that the compiler calls on its own. The rest of what it brings for that stays
/// hidden, because ours passes numbers with a fraction in another way.
const FOR_COMPILERS: [&str; 6] = ["bcmp", "memcmp", "memcpy", "memmove", "memset", "strlen"];

/// Builds `fish`, and puts it beside our own programs. The library must be built already.
pub fn build() -> Result<()> {
    let target = root().join("target");
    let source = source(&target)?;
    let library = library(&target)?;
    let script = root().join("user/user.ld");
    // Cargo doesn't know what the linker reads.
    let mut hash = Sha256::new();
    hash.update(fs::read(library.join("libc.a"))?);
    hash.update(fs::read(&script)?);
    let hash = format!("{:x}", hash.finalize());

    let compiler = env::var("CC").unwrap_or_else(|_| "cc".into());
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

/// Makes `libc.a`. Returns the directory that it is in.
///
/// The archive from Cargo has the core library of Rust in it, and its own idea of what the
/// compiler needs. A program in Rust brings those too, so here they become part of one
/// object that only shows the names from C.
fn library(target: &Path) -> Result<PathBuf> {
    let archive = built(LIBRARY);
    let dir = target.join("libc");
    let library = dir.join("libc.a");
    let hash = format!("{:x}", Sha256::digest(fs::read(&archive)?));
    let made_from = dir.join("made-from");
    if fs::read_to_string(&made_from).is_ok_and(|old| old == hash) && library.exists() {
        return Ok(dir);
    }
    let sysroot = output(
        Command::new("rustc")
            .args(["--print", "sysroot"])
            .current_dir(root()),
    )?;
    let version = output(Command::new("rustc").arg("-vV").current_dir(root()))?;
    let host = version.lines().find_map(|line| line.strip_prefix("host: "));
    let targets = Path::new(sysroot.trim()).join("lib/rustlib");
    let tools = targets.join(host.ok_or("rustc doesn't say what it runs on")?);
    let tools = tools.join("bin");

    // The linker takes all of these, and from the rest only what they need.
    let parts = dir.join("parts");
    if parts.exists() {
        fs::remove_dir_all(&parts)?;
    }
    fs::create_dir_all(&parts)?;
    let archiver = env::var("AR").unwrap_or_else(|_| "ar".into());
    let members = output(Command::new(&archiver).arg("t").arg(&archive))?;
    let members: Vec<_> = members.lines().filter(|name| is_ours(name)).collect();
    check(
        Command::new(&archiver)
            .current_dir(&parts)
            .arg("x")
            .arg(&archive)
            .args(&members),
    )?;
    let whole = dir.join("whole.o");
    check(
        Command::new(tools.join("rust-lld"))
            .current_dir(&parts)
            .args(["-flavor", "gnu", "-r", "-o"])
            .arg(&whole)
            .args(FOR_COMPILERS.iter().flat_map(|name| ["-u", name]))
            .args(&members)
            .arg(&archive),
    )?;

    let names = names(&fs::read(&whole)?)?;
    let shown = dir.join("names");
    fs::write(&shown, names.join("\n"))?;
    // The headers rename these, because Rust code here has others with the usual names.
    let renamed = names.iter().filter_map(|name| {
        let usual = name.strip_prefix("c_")?;
        Some(format!("{name} {usual}\n"))
    });
    let renames = dir.join("renames");
    fs::write(&renames, renamed.collect::<String>())?;
    let copy = |option: &str, list: &Path, from: &Path, to: &Path| {
        check(
            Command::new(tools.join("rust-objcopy"))
                .arg(format!("{option}={}", list.display()))
                .args([from, to]),
        )
    };
    let hidden = dir.join("hidden.o");
    let object = dir.join("libc.o");
    copy("--keep-global-symbols", &shown, &whole, &hidden)?;
    copy("--redefine-syms", &renames, &hidden, &object)?;
    if library.exists() {
        fs::remove_file(&library)?;
    }
    check(
        Command::new(&archiver)
            .arg("crs")
            .arg(&library)
            .arg(&object),
    )?;
    // Rust asks for this one too, even if a panic ends the program.
    let unwind = targets.join(TARGET).join("lib/self-contained/libunwind.a");
    fs::copy(unwind, dir.join("libunwind.a"))?;
    for file in [whole, hidden, object] {
        fs::remove_file(file)?;
    }
    fs::remove_dir_all(parts)?;
    fs::write(made_from, hash)?;
    Ok(dir)
}

/// Whether part of the archive comes from our own code or from C, not from Rust itself.
fn is_ours(member: &str) -> bool {
    let name = member.split('-').next().unwrap_or_default();
    let is_c_of_rust = name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit());
    !matches!(name, "alloc" | "compiler_builtins" | "core" | "libm") && !is_c_of_rust
}

/// The functions and variables in an object that have a name in C.
fn names(object: &[u8]) -> Result<Vec<String>> {
    use object::{Object, ObjectSymbol};
    let file = object::File::parse(object)?;
    let mut names = Vec::new();
    for symbol in file.symbols() {
        let name = symbol.name()?;
        let is_shown = !symbol.is_undefined() && symbol.is_global() && !symbol.is_weak();
        let is_c = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && ["_R", "_ZN", "__rust", "rust_"]
                .iter()
                .all(|start| !name.starts_with(start))
            // Only for `long double`, or for processors without some instruction.
            && !name.starts_with("__popcount");
        if is_shown && is_c {
            names.push(name.to_owned());
        }
    }
    names.extend(FOR_COMPILERS.map(String::from));
    names.sort();
    names.dedup();
    Ok(names)
}

fn output(command: &mut Command) -> Result<String> {
    let program = command.get_program().to_string_lossy().into_owned();
    let output = command.output().map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        return Err(format!("{program} failed: {}", output.status).into());
    }
    Ok(String::from_utf8(output.stdout)?)
}
