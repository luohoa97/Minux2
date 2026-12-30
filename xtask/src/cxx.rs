//! Builds the C++ library that programs link to: libc++ from LLVM, with its parts for
//! exceptions. All of it ends up in one archive.

use crate::{Result, check, qt, root};
use build_c::{
    clang::tool,
    record::{self, Headers, Record},
};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    thread,
};

/// What other systems call parts of the same library.
const PARTS: &[&str] = &["c++abi", "unwind"];

/// The unwinder's files. The others there are for other processors and systems.
const UNWIND: &[&str] = &[
    "libunwind.cpp",
    "UnwindLevel1.c",
    "UnwindLevel1-gcc-ext.c",
    "UnwindRegistersRestore.S",
    "UnwindRegistersSave.S",
];

/// These would bring functions that `libcxxabi` has too, or are only for programs without
/// exceptions.
const LEFT_OUT: &[&str] = &["libcxx/src/new.cpp", "libcxxabi/src/cxa_noexception.cpp"];

/// Adds the C++ library and its headers to a sysroot that has the C library.
pub fn add(sysroot: &Path) -> Result<()> {
    let ours = root().join("user/cxx");
    let source = ours.join("source");
    let headers = sysroot.join("include/c++/v1");
    for from in ["libcxx/include", "libcxxabi/include", "libunwind/include"] {
        crate::sysroot::copy(&source.join(from), &headers)?;
    }
    crate::sysroot::copy(&ours.join("config"), &headers)?;

    // The compiler reads these from a place where only what changed gets a new time.
    let built = root().join("target/cxx");
    let stable = built.join("sysroot");
    for name in ["etc", "include"] {
        qt::update_sysroot(&sysroot.join(name), &stable.join(name))?;
    }
    let archive = built.join("libc++.a");
    build(&source, &stable.join("etc"), &built, &archive)?;
    fs::copy(archive, sysroot.join("lib/libc++.a"))?;
    for part in PARTS {
        // An archive without files.
        fs::write(sysroot.join(format!("lib/lib{part}.a")), "!<arch>\n")?;
    }
    Ok(())
}

/// Compiles what changed since the last time. `etc` has the settings for the compiler.
fn build(source: &Path, etc: &Path, built: &Path, archive: &Path) -> Result<()> {
    let settings = etc.join("x86_64-unknown-minux.cfg");
    let mut all: Vec<PathBuf> = UNWIND
        .iter()
        .map(|file| source.join("libunwind/src").join(file))
        .collect();
    for part in ["libcxx/src", "libcxxabi/src"] {
        all.extend(files(&source.join(part))?.into_iter().filter(|file| {
            file.extension().is_some_and(|e| e == "cpp")
                && !LEFT_OUT.iter().any(|left_out| file.ends_with(left_out))
        }));
    }
    let mut version = Command::new(tool("clang"))
        .arg("--version")
        .output()?
        .stdout;
    version.extend(fs::read(&settings)?);
    let setup = record::setup(&version, &[]);
    // As the settings name it.
    let headers = Headers::new(etc.join("../include"), built.join("headers"));
    let mut objects = Vec::new();
    let mut old = Vec::new();
    for file in &all {
        let command = compiler(source, &settings, file);
        let arguments = command.get_args().chain([file.as_os_str()]);
        let arguments: Vec<_> = arguments
            .map(|argument| argument.to_string_lossy().into_owned())
            .collect();
        let record = Record::new(&setup, &arguments);
        let object = built.join(format!("{}.o", record.id()));
        if record.up_to_date(&object, &headers).is_none() {
            old.push((command, file, record, object.clone()));
        }
        objects.push(object);
    }
    if old.is_empty() && archive.exists() {
        return Ok(());
    }
    println!(
        "Building the C++ library, {} of {} files",
        old.len(),
        all.len()
    );
    let next = Mutex::new(old.into_iter());
    let work = || {
        loop {
            let one = next.lock().map_err(|error| error.to_string())?.next();
            let Some((mut command, file, record, object)) = one else {
                return Ok::<_, String>(());
            };
            record.compile(&object, &headers, |list| {
                command.arg("-c").arg(file).arg("-o").arg(&object);
                command.arg("-MD").arg("-MF").arg(list);
                let file = file.display();
                assert!(check(&mut command).is_ok(), "can't compile {file}");
            });
        }
    };
    thread::scope(|scope| {
        let workers: Vec<_> = (0..thread::available_parallelism()?.get())
            .map(|_| scope.spawn(work))
            .collect();
        for worker in workers {
            worker
                .join()
                .map_err(|_| "the C++ library doesn't compile")??;
        }
        Result::Ok(())
    })?;
    // It would keep files that are gone, and be there although this stopped halfway.
    if archive.exists() {
        fs::remove_file(archive)?;
    }
    check(
        Command::new(tool("llvm-ar"))
            .arg("crs")
            .arg(archive)
            .args(&objects),
    )
}

/// The compiler with the options for one file.
fn compiler(source: &Path, settings: &Path, file: &Path) -> Command {
    let is_cpp = file.extension().is_some_and(|e| e == "cpp");
    let mut command = Command::new(tool(if is_cpp { "clang++" } else { "clang" }));
    command
        .arg(format!("--config={}", settings.display()))
        // Nothing is hidden, because a program's shared libraries use this one too.
        .args(["-O2", "-DNDEBUG", "-ffunction-sections", "-fdata-sections"]);
    let include = |command: &mut Command, dir: &str| {
        command.arg(format!("-I{}", source.join(dir).display()));
    };
    if file.starts_with(source.join("libunwind")) {
        // The C library tells it where the program and each shared library have their tables.
        command.args([
            "-D_LIBUNWIND_USE_DL_ITERATE_PHDR",
            "-D_LIBUNWIND_IS_NATIVE_ONLY",
        ]);
        include(&mut command, "libunwind/include");
        if is_cpp {
            command.args(["-std=c++17", "-fno-exceptions", "-fno-rtti"]);
        } else if file.extension().is_some_and(|e| e == "c") {
            command.args(["-std=c99", "-fexceptions"]);
        }
        return command;
    }
    command
        .arg("-std=c++23")
        .arg("-D_LIBCPP_BUILDING_LIBRARY")
        // `unistd.h` doesn't promise all timers of POSIX, but this clock is there.
        .arg("-D_LIBCPP_HAS_CLOCK_GETTIME")
        .arg("-DLIBC_NAMESPACE=__llvm_libc_common_utils");
    include(&mut command, "libcxx/src");
    if file.starts_with(source.join("libcxxabi")) {
        command.args([
            "-D_LIBCXXABI_BUILDING_LIBRARY",
            "-DLIBCXXABI_USE_LLVM_UNWINDER",
        ]);
    } else {
        command.arg("-DLIBCXX_BUILDING_LIBCXXABI");
        include(&mut command, "libc");
    }
    command
}

/// All files in a directory and those below, always in the same order.
fn files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut all = Vec::new();
    let mut entries = fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    entries.sort();
    for path in entries {
        if path.is_dir() {
            all.extend(files(&path)?);
        } else {
            all.push(path);
        }
    }
    Ok(all)
}
