//! Everything that a compiler needs to build ordinary C programs for Minux: headers, the
//! C library and settings, in one directory. It can be copied to anywhere.

use crate::{Result, TARGET, built, check, clang, cxx, fish::output, libraries, root};
use build_c::clang::tool;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env,
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

/// The target that Rust's standard library comes from.
const RUST_TARGET: &str = "x86_64-unknown-linux-musl";

/// What the archive is called that Cargo makes.
const LIBRARY: &str = "libminux_c.a";

/// Functions that the compiler calls on its own. The rest of what it brings for that stays
/// hidden, because ours passes numbers with a fraction in another way.
const FOR_COMPILERS: [&str; 6] = ["bcmp", "memcmp", "memcpy", "memmove", "memset", "strlen"];

/// Libraries that programs ask for because they are separate on other systems. Here, all
/// of it is in `libc.a`, or in the compiler itself. Without the last one, Clang takes that of
/// this computer's GCC, if there is one.
const PARTS: &[&str] = &["m", "pthread", "rt", "dl", "util", "atomic"];

/// Builds the archive that [`library`] starts from.
pub fn archive() -> Result<()> {
    clang::get()?;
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
    )
}

/// Makes `target/sysroot`, and returns its path.
pub fn make() -> Result<PathBuf> {
    archive()?;
    let sysroot = root().join("target/sysroot");
    if sysroot.exists() {
        fs::remove_dir_all(&sysroot)?;
    }
    copy(&root().join("sysroot"), &sysroot)?;
    copy(&root().join("user/libc/include"), &sysroot.join("include"))?;
    let library = sysroot.join("lib");
    fs::create_dir_all(&library)?;
    fs::copy(self::library()?.join("libc.a"), library.join("libc.a"))?;
    fs::copy(compiler_builtins()?, library.join("libclang_rt.builtins.a"))?;
    fs::write(library.join("minux.ld"), linker_script()?)?;
    shared_part(&library)?;
    let settings = sysroot.join("etc");
    fs::write(
        settings.join("x86_64-unknown-minux-modules.cfg"),
        for_modules(&fs::read_to_string(
            settings.join("x86_64-unknown-minux.cfg"),
        )?)?,
    )?;
    for part in PARTS {
        // An archive without files.
        fs::write(library.join(format!("lib{part}.a")), "!<arch>\n")?;
    }
    cxx::add(&sysroot)?;
    // Meson has no way to say "next to this file".
    let meson = sysroot.join("share/meson/minux.ini");
    let settings = fs::read_to_string(&meson)?;
    let path = sysroot.to_str().ok_or("the path isn't UTF-8")?;
    fs::write(&meson, settings.replace("@SYSROOT@", path))?;
    Ok(sysroot)
}

/// Settings for programs that open shared libraries while they run. Nobody knows yet what those
/// use, so the program has all of the C++ library, and shows everything to them.
fn for_modules(settings: &str) -> Result<String> {
    const PART: &str = "\n-lc++\n";
    const ALL: &str = "\n-Wl,--export-dynamic\n\
        -Wl,--whole-archive -lc++ -Wl,--no-whole-archive\n";
    if !settings.contains(PART) {
        return Err("the settings don't name the C++ library".into());
    }
    Ok(settings.replace(PART, ALL))
}

/// Makes what each shared library has in it: something with an address of its own, by which
/// C++ knows them apart.
fn shared_part(library: &Path) -> Result<()> {
    let built = root().join("target/libc");
    let source = built.join("library.c");
    let object = built.join("library.o");
    let line = "__attribute__((visibility(\"hidden\"))) void *__dso_handle = &__dso_handle;\n";
    fs::write(&source, line)?;
    check(
        Command::new(tool("clang"))
            .args(["--target=x86_64-unknown-linux-musl", "-fPIC", "-c"])
            .arg(&source)
            .arg("-o")
            .arg(&object),
    )?;
    check(
        Command::new(tool("llvm-ar"))
            .arg("crs")
            .arg(library.join("libminux-library.a"))
            .arg(&object),
    )
}

/// The one of our own programs, with the tables that exceptions in C++ need, and those for
/// shared libraries. Rust programs here never unwind, so theirs would only take space.
fn linker_script() -> Result<String> {
    const LAST: &str = "        __init_array_end = .;\n    } :rodata\n";
    const GOT: &str = "*(.got .got.*) ";
    const TEXT: &str = "*(.text .text.*) } :text\n";
    const LEFT_OUT: &str = "*(.eh_frame*) ";
    const TABLES: &str = "\
    .eh_frame_hdr : { *(.eh_frame_hdr) } :rodata
    __eh_frame_hdr_start = SIZEOF(.eh_frame_hdr) > 0 ? ADDR(.eh_frame_hdr) : 0;
    __eh_frame_hdr_end = SIZEOF(.eh_frame_hdr) > 0 ? . : 0;
    .eh_frame : {
        __eh_frame_start = .;
        KEEP(*(.eh_frame))
        __eh_frame_end = .;
    } :rodata
    /* For the loader of shared libraries, in the C library. */
    .dynsym : { *(.dynsym) } :rodata
    .gnu.hash : { *(.gnu.hash) } :rodata
    .hash : { *(.hash) } :rodata
    .dynstr : { *(.dynstr) } :rodata
    .rela.dyn : { *(.rela.dyn) } :rodata
    .relr.dyn : { *(.relr.dyn) } :rodata
    .rela.plt : { *(.rela.plt) } :rodata
    /* The loader writes to these pages, and nobody does later. */
    . = ALIGN(4K);
    __relocated_start = .;
    .dynamic : { *(.dynamic) } :rodata
    .got : { *(.got .got.*) } :rodata
    __relocated_end = ALIGN(4K);
    /* Exceptions pass through functions in Rust as if those had nothing to clean up. */
    PROVIDE(rust_eh_personality = 0);
";
    let script = fs::read_to_string(root().join("user/user.ld"))?;
    if [LAST, GOT, TEXT, LEFT_OUT]
        .iter()
        .any(|part| !script.contains(part))
    {
        return Err("user.ld has no place for the tables of C programs".into());
    }
    Ok(script
        .replace(GOT, "")
        .replace(
            TEXT,
            &format!("{TEXT}    .plt : {{ *(.plt .plt.*) }} :text\n"),
        )
        .replace(LAST, &format!("{LAST}{TABLES}"))
        .replace(LEFT_OUT, ""))
}

/// What compilers call on their own, for example to divide numbers of 128 bits. Rust comes
/// with it for every target, and that for musl passes fractions like C does.
fn compiler_builtins() -> Result<PathBuf> {
    let directory = rust_library()?.join(RUST_TARGET).join("lib");
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let name = entry.file_name().into_string().unwrap_or_default();
        if name.starts_with("libcompiler_builtins-") && name.ends_with(".rlib") {
            return Ok(entry.path());
        }
    }
    Err(format!("Rust has no library for {RUST_TARGET}").into())
}

/// The path of one of the tools that come with Rust.
pub fn rust_tool(name: &str) -> Result<PathBuf> {
    let version = output(Command::new("rustc").arg("-vV").current_dir(root()))?;
    let host = version.lines().find_map(|line| line.strip_prefix("host: "));
    let host = host.ok_or("rustc doesn't say what it runs on")?;
    Ok(rust_library()?.join(host).join("bin").join(name))
}

/// Where Rust keeps the libraries of its targets.
fn rust_library() -> Result<PathBuf> {
    let sysroot = output(
        Command::new("rustc")
            .args(["--print", "sysroot"])
            .current_dir(root()),
    )?;
    Ok(Path::new(sysroot.trim()).join("lib/rustlib"))
}

pub fn copy(from: &Path, to: &Path) -> io::Result<()> {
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

/// A command that links programs with our Clang. It looks for the linker in `PATH`, where
/// not every computer has one, so ours is there too.
fn linking(program: impl AsRef<OsStr>) -> Result<Command> {
    let mut path: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect();
    path.extend(tool("clang").parent().map(Path::to_path_buf));
    let mut command = Command::new(program);
    command.env("PATH", env::join_paths(path)?);
    Ok(command)
}

/// Builds the C++ test, and returns where it is.
pub fn cxx_test() -> Result<PathBuf> {
    let settings = make()?.join("etc/x86_64-unknown-minux.cfg");
    let program = root().join("target/cxx-test");
    check(
        linking(tool("clang++"))?
            .arg(format!("--config={}", settings.display()))
            .args(["-std=c++20", "-O2", "-Wall", "-Wextra", "-Werror"])
            .arg(root().join("user/cxx/test/test.cc"))
            .arg("-o")
            .arg(&program),
    )?;
    Ok(program)
}

/// Builds the test of shared libraries. Returns where the program is, and the libraries.
pub fn library_test() -> Result<(PathBuf, [PathBuf; 2])> {
    let sysroot = make()?;
    let source = root().join("user/libc/test/libraries");
    let place = root().join("target/library-test");
    fs::create_dir_all(&place)?;
    let build = |file: &str, settings: &str, result: &str, more: &[&str]| {
        let result = place.join(result);
        let settings = sysroot.join("etc").join(settings);
        check(
            linking(tool("clang++"))?
                .arg(format!("--config={}", settings.display()))
                .args(["-std=c++20", "-O2", "-Wall", "-Wextra", "-Werror"])
                .arg(source.join(file))
                .arg("-L")
                .arg(&place)
                .args(more)
                .arg("-o")
                .arg(&result),
        )?;
        Result::Ok(result)
    };
    let shared = "x86_64-unknown-minux-library.cfg";
    let name = "-Wl,-soname,libtest-first.so";
    let first = build("first.cc", shared, "libtest-first.so", &[name])?;
    let more = ["-Wl,-soname,libtest-second.so", "-ltest-first"];
    let second = build("second.cc", shared, "libtest-second.so", &more)?;
    let more = ["-Wl,-Bdynamic", "-ltest-first"];
    let settings = "x86_64-unknown-minux-modules.cfg";
    let program = build("main.cc", settings, "library-test", &more)?;
    Ok((program, [first, second]))
}

/// Builds a program from this one file, which uses the bus, and returns where it is.
pub fn bus_test(source: &str) -> Result<PathBuf> {
    let sysroot = make()?;
    libraries::add(&sysroot)?;
    let source = root().join(source);
    let name = source.file_stem().expect("it's a file");
    let program = root().join("target").join(name);
    check(
        linking(tool("clang"))?
            .arg(format!(
                "--config={}",
                sysroot.join("etc/x86_64-unknown-minux.cfg").display()
            ))
            .arg("-I")
            .arg(sysroot.join("include/dbus-1.0"))
            .args(["-O2", "-Wall", "-Wextra", "-Werror"])
            .arg(&source)
            .arg("-ldbus-1")
            .arg("-o")
            .arg(&program),
    )?;
    Ok(program)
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
    let compiler = format!(
        "CC={} --config={}",
        tool("clang").display(),
        settings.display()
    );
    check(
        linking("make")?
            .current_dir(&place)
            .args(["--silent", &compiler]),
    )?;
    Ok(place.join("hello"))
}

/// Makes `libc.a`. Returns the directory that it is in.
///
/// The archive from Cargo has the core library of Rust in it, and its own idea of what the
/// compiler needs. A program in Rust brings those too, so here they become part of one
/// object that only shows the names from C.
pub fn library() -> Result<PathBuf> {
    let target = root().join("target");
    let archive = built(LIBRARY);
    let dir = target.join("libc");
    let library = dir.join("libc.a");
    let mut hash = Sha256::new();
    hash.update(fs::read(&archive)?);
    // How it's made matters too.
    hash.update(include_str!("sysroot.rs"));
    let hash = format!("{:x}", hash.finalize());
    let made_from = dir.join("made-from");
    if fs::read_to_string(&made_from).is_ok_and(|old| old == hash) && library.exists() {
        return Ok(dir);
    }
    // The linker takes all of these, and from the rest only what they need.
    let parts = dir.join("parts");
    if parts.exists() {
        fs::remove_dir_all(&parts)?;
    }
    fs::create_dir_all(&parts)?;
    let archiver = tool("llvm-ar");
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
        Command::new(rust_tool("rust-lld")?)
            .current_dir(&parts)
            .args(["-flavor", "gnu", "-r", "-o"])
            .arg(&whole)
            .args(FOR_COMPILERS.iter().flat_map(|name| ["-u", name]))
            .args(&members)
            .arg(&archive),
    )?;

    let mut names: BTreeSet<_> = FOR_COMPILERS.map(String::from).into();
    for member in &members {
        names.extend(own_names(&fs::read(parts.join(member))?)?);
    }
    let names = Vec::from_iter(names);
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
            Command::new(rust_tool("rust-objcopy")?)
                .arg(format!("{option}={}", list.display()))
                .args([from, to]),
        )
    };
    let hidden = dir.join("hidden.o");
    let object = dir.join("libc.o");
    copy("--keep-global-symbols", &shown, &whole, &hidden)?;
    copy("--redefine-syms", &renames, &hidden, &object)?;
    // A program can bring its own version of a function, as with other C libraries. Those
    // are many small files, and this is one.
    check(
        Command::new(rust_tool("rust-objcopy")?)
            .arg("--weaken")
            // Rust hides its own version of these, but shared libraries need them too.
            .args(FOR_COMPILERS.map(|name| format!("--set-symbol-visibility={name}=default")))
            .arg(&object),
    )?;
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
    let unwind = rust_library()?
        .join(RUST_TARGET)
        .join("lib/self-contained/libunwind.a");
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
fn own_names(object: &[u8]) -> Result<Vec<String>> {
    use object::{Object, ObjectSymbol};
    let file = object::File::parse(object)?;
    let mut names = Vec::new();
    for symbol in file.symbols() {
        let name = symbol.name()?;
        let is_c = name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && ["_R", "_ZN", "__rust", "rust_", "minux_"]
                .iter()
                .all(|start| !name.starts_with(start))
            // Only these are for other programs.
            || ["minux_jit_", "minux_login_", "minux_sound_", "minux_picker_", "minux_drops_", "minux_screen_", "minux_volume_", "minux_rights", "minux_may_prompt", "minux_open_input"]
                .iter()
                .any(|start| name.starts_with(start));
        if symbol.is_definition() && symbol.is_global() && is_c {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}
