//! Builds the C++ library that programs link to: libc++ from LLVM, with its parts for
//! exceptions. All of it ends up in one archive.

use crate::{Result, check, root};
use build_c::clang::tool;
use sha2::{Digest, Sha256};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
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

    let settings = sysroot.join("etc/x86_64-unknown-minux.cfg");
    let mut hash = Sha256::new();
    hash.update(
        Command::new(tool("clang"))
            .arg("--version")
            .output()?
            .stdout,
    );
    hash.update(include_bytes!("cxx.rs"));
    hash.update(fs::read(&settings)?);
    for file in files(&source)?
        .into_iter()
        .chain(files(&sysroot.join("include"))?)
    {
        hash.update(file.to_string_lossy().as_bytes());
        hash.update(fs::read(file)?);
    }
    let hash = format!("{:x}", hash.finalize());
    let built = root().join("target/cxx");
    let archive = built.join("libc++.a");
    let made_from = built.join("made-from");
    if fs::read_to_string(&made_from).ok().as_ref() != Some(&hash) || !archive.exists() {
        if built.exists() {
            fs::remove_dir_all(&built)?;
        }
        fs::create_dir_all(&built)?;
        println!("Building the C++ library");
        build(&source, &settings, &built, &archive)?;
        fs::write(made_from, hash)?;
    }
    fs::copy(archive, sysroot.join("lib/libc++.a"))?;
    for part in PARTS {
        // An archive without files.
        fs::write(sysroot.join(format!("lib/lib{part}.a")), "!<arch>\n")?;
    }
    Ok(())
}

fn build(source: &Path, settings: &Path, built: &Path, archive: &Path) -> Result<()> {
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
    let objects: Vec<PathBuf> = (0..all.len())
        .map(|i| built.join(format!("{i}.o")))
        .collect();
    let next = AtomicUsize::new(0);
    let work = || {
        while let Some((file, object)) = {
            let i = next.fetch_add(1, Ordering::Relaxed);
            all.get(i).zip(objects.get(i))
        } {
            let mut command = compiler(source, settings, file);
            command.arg("-c").arg(file).arg("-o").arg(object);
            check(&mut command).map_err(|error| error.to_string())?;
        }
        Ok(())
    };
    thread::scope(|scope| {
        let workers: Vec<_> = (0..thread::available_parallelism()?.get())
            .map(|_| scope.spawn(work))
            .collect();
        for worker in workers {
            let result: std::result::Result<(), String> =
                worker.join().map_err(|_| "a worker panicked")?;
            result?;
        }
        Result::Ok(())
    })?;
    check(
        Command::new(tool("llvm-ar"))
            .arg("crs")
            .arg(archive)
            .args(&objects),
    )?;
    for object in objects {
        fs::remove_file(object)?;
    }
    Ok(())
}

/// The compiler with the options for one file.
fn compiler(source: &Path, settings: &Path, file: &Path) -> Command {
    let is_cpp = file.extension().is_some_and(|e| e == "cpp");
    let mut command = Command::new(tool(if is_cpp { "clang++" } else { "clang" }));
    command
        .arg(format!("--config={}", settings.display()))
        .args(["-O2", "-DNDEBUG", "-ffunction-sections", "-fdata-sections"])
        .args(["-fvisibility=hidden"]);
    let include = |command: &mut Command, dir: &str| {
        command.arg(format!("-I{}", source.join(dir).display()));
    };
    if file.starts_with(source.join("libunwind")) {
        // It finds the tables by names from the linker script.
        command.args(["-D_LIBUNWIND_IS_BAREMETAL", "-D_LIBUNWIND_IS_NATIVE_ONLY"]);
        include(&mut command, "libunwind/include");
        if is_cpp {
            command.args(["-std=c++17", "-fno-exceptions", "-fno-rtti"]);
        } else if file.extension().is_some_and(|e| e == "c") {
            command.args(["-std=c99", "-fexceptions"]);
        }
        return command;
    }
    command
        .args(["-std=c++23", "-fvisibility-inlines-hidden"])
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
