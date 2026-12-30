//! Puts Qt and KDE's own libraries into one shared library, which all programs of a finished
//! build use. Without it, each program has its own copy of most of them.
//!
//! CMake builds everything as if there were no shared libraries, so no package has to know.
//! This starts from what the programs are linked from, and changes only the last step. That
//! also means that the library fits only these programs: it has what they use, and shows
//! only those names.
//!
//! What they use is protected: the library always takes its own, as with DLLs on Windows.
//! Qt and KDE can cope with that, and there are far fewer names to look up at each start.

use crate::{Entry, Result, check, lxqt::replace, qt};
use build_c::clang::tool;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    thread,
};

const NAME: &str = "libkde.so";
/// Where it goes in a finished build.
pub const LIBRARY: &str = "root/usr/lib/libkde.so";

/// Scratch files. Everything in here fits the library.
const PLACE: &str = "bundle";
/// Exists once all of it is done, and says how. Change [`VERSION`] if this file does something
/// else than before.
const DONE: &str = "bundle/done";
const VERSION: &str = "1";
/// Instead of the version, for a build from before its objects could be in a library.
const TOO_OLD: &str = "too old";

/// Qt says with this which version a program was built with, by symbol versions. The loader has
/// none.
const VERSION_TAGS: &str = "qversiontagging.cpp.o";

/// How the linker complains about objects that were compiled without `-fPIC`.
const NOT_MOVABLE: &str = "recompile with -fPIC";

/// The build that has one, if anything needed that build so far.
static LINKED: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Adds the library to an image with programs that need it. Those come from `kde.rs`, but this
/// isn't there, because all finished builds would have to be made again after each change.
pub fn add_to_usr(usr: &mut Vec<Entry>) -> Result<()> {
    let Some(place) = LINKED.lock().unwrap().clone() else {
        return Ok(());
    };
    let library = place.join(LIBRARY);
    let stripped = library.with_extension("stripped");
    qt::strip(&library, &stripped)?;
    let entry = |path: String, contents| Entry { path, contents };
    let new = vec![
        entry("lib".to_owned(), None),
        entry(format!("lib/{NAME}"), Some(fs::read(stripped)?)),
    ];
    replace(usr, new);
    Ok(())
}

/// Qt's descriptions of basic types such as `int`, and the file with them. The code of programs
/// can only reach its own copy. Qt compares their numbers too, because it's the same with DLLs.
const TYPES: &str = "QMetaTypeInterfaceWrapper";
const TYPES_FILE: &str = "qmetatype.cpp.o";
const OWN_TYPES: &str = "types.o";

/// What `user/kde/glue/bus.cpp` puts in place of a function in Qt, see `find.cmake`.
const WRAPPED: &str = "_ZNK15QDBusConnection9interfaceEv";
const WRAPPER_FILE: &str = "/glue/bus.cpp.o";

/// Parts of KDE's frameworks that are in files of their own.
const HELPERS: [&str; 3] = [
    "libkcmutils_logging_STATIC.a",
    "libknscore_jobs_static.a",
    "libktranscript.a",
];

/// Whether it goes into the library. Plugins don't, because each program has others. Neither
/// do the parts of single programs: some have classes with the same names.
fn is_shared(input: &str) -> bool {
    if input.ends_with(WRAPPER_FILE) {
        return true;
    }
    let (directory, name) = input.rsplit_once('/').unwrap_or(("", input));
    name.ends_with(".a")
        && directory.ends_with("/lib")
        && (name.starts_with("libQt6") || name.starts_with("libKF6") || HELPERS.contains(&name))
}

/// Links the library of the build in `place`, if that isn't done yet. Returns whether there
/// is one. `links` are files with the arguments for the linker, for each program.
pub fn link(place: &Path, links: &[PathBuf]) -> Result<bool> {
    let has_library = link_library(place, links)?;
    if has_library {
        *LINKED.lock().unwrap() = Some(place.to_owned());
    }
    Ok(has_library)
}

fn link_library(place: &Path, links: &[PathBuf]) -> Result<bool> {
    let done = place.join(DONE);
    match fs::read_to_string(&done).ok().as_deref() {
        Some(VERSION) if place.join(LIBRARY).exists() => return Ok(true),
        Some(TOO_OLD) => return Ok(false),
        _ => {}
    }
    let scratch = place.join(PLACE);
    if scratch.exists() {
        fs::remove_dir_all(&scratch)?;
    }
    fs::create_dir_all(&scratch)?;
    println!("Linking the library that KDE's programs share");
    let mut inputs = BTreeSet::new();
    for link in links {
        let text = fs::read_to_string(link)?;
        let files = text.lines().filter(|line| line.starts_with("objects/"));
        inputs.extend(files.map(str::to_owned));
    }
    let (shared, others): (Vec<_>, Vec<_>) = inputs.into_iter().partition(|path| is_shared(path));
    let has = symbols(place, &shared)?.has;
    let others = symbols(place, &others)?;
    let mut wanted = others.wants;
    wanted.insert(format!("__wrap_{WRAPPED}"));
    let core = shared
        .iter()
        .position(|path| path.ends_with("/libQt6Core.a"))
        .ok_or("KDE's programs don't use Qt, which can't be right")?;
    wanted.extend(link_types(place, &shared[core], &wanted, &has)?);
    // Some parts of KDE have something of their own with a name that's in the library too, such
    // as newer versions of Wayland's protocols. They have to get theirs.
    let names: Vec<_> = has
        .intersection(&wanted)
        .filter(|name| !others.own.contains(*name))
        .map(String::as_str)
        .collect();

    // In a static build, everything is hidden.
    let list = scratch.join("names");
    fs::write(&list, names.join("\n"))?;
    let copies: Vec<_> = (0..shared.len())
        .map(|i| format!("{PLACE}/{i}.a"))
        .collect();
    let cpus = thread::available_parallelism()?.get();
    let mut pairs = shared.iter().zip(&copies).peekable();
    while pairs.peek().is_some() {
        let running: Vec<_> = pairs
            .by_ref()
            .take(cpus)
            .map(|(from, to)| {
                let mut command = Command::new(tool("llvm-objcopy"));
                command
                    .current_dir(place)
                    .arg(format!(
                        "--set-symbols-visibility={}=protected",
                        list.display()
                    ))
                    .args([from, to]);
                command.spawn()
            })
            .collect::<std::io::Result<_>>()?;
        for mut one in running {
            if !one.wait()?.success() {
                return Err("llvm-objcopy failed".into());
            }
        }
    }
    check(Command::new(tool("llvm-ar")).current_dir(place).args([
        "d",
        &copies[core],
        VERSION_TAGS,
    ]))?;

    let mut version = "{ global:\n".to_owned();
    let mut arguments = String::new();
    for name in &names {
        version += &format!("\"{name}\";\n");
        arguments += &format!("-u\n{name}\n");
    }
    version += "local: *; };\n";
    fs::write(scratch.join("version"), version)?;
    arguments += &format!("--start-group\n{}\n--end-group\n", copies.join("\n"));
    fs::write(scratch.join("arguments"), arguments)?;
    let library = place.join(LIBRARY);
    if let Some(directory) = library.parent() {
        fs::create_dir_all(directory)?;
    }
    let result = Command::new(tool("ld.lld"))
        .current_dir(place)
        .args(["-shared", "-soname", NAME, "--gc-sections"])
        // As in `x86_64-unknown-minux-library.cfg`.
        .args([
            "-z",
            "separate-loadable-segments",
            "-z",
            "max-page-size=4096",
        ])
        .args([
            "--eh-frame-hdr",
            "--hash-style=gnu",
            "--pack-dyn-relocs=relr",
        ])
        // As the programs, see `find.cmake`.
        .args(["-z", "muldefs"])
        .args(["--wrap", WRAPPED])
        .arg(format!("--version-script={PLACE}/version"))
        .arg(format!("@{PLACE}/arguments"))
        .args([
            "-L",
            "sysroot/lib",
            "-lminux-library",
            "-lclang_rt.builtins",
        ])
        .args(["-o", LIBRARY])
        .output()?;
    let is_too_old = if result.status.success() {
        // It has everything that a program needs from these.
        for link in links {
            let text = fs::read_to_string(link)?;
            let mut own = format!("{PLACE}/{OWN_TYPES}\n{LIBRARY}\n");
            for line in text.lines().filter(|line| !is_shared(line)) {
                own += line;
                own.push('\n');
            }
            fs::write(scratch.join(link.file_name().unwrap_or_default()), own)?;
        }
        false
    } else {
        let problem = String::from_utf8_lossy(&result.stderr);
        if !problem.contains(NOT_MOVABLE) {
            eprintln!("{problem}");
            return Err("KDE's shared library can't be linked".into());
        }
        true
    };
    for copy in &copies {
        fs::remove_file(place.join(copy))?;
    }
    if is_too_old {
        println!("This build of KDE is too old for that, so each program has its own copy");
    }
    fs::write(done, if is_too_old { TOO_OLD } else { VERSION })?;
    Ok(!is_too_old)
}

/// Cuts the descriptions of types that programs use out of Qt, without anything that has to be
/// there only once. Returns the names that they want from the library, which has `shared`.
fn link_types(
    place: &Path,
    core: &str,
    wanted: &BTreeSet<String>,
    shared: &BTreeSet<String>,
) -> Result<BTreeSet<String>> {
    let scratch = place.join(PLACE);
    let file = scratch.join(TYPES_FILE);
    check(
        Command::new(tool("llvm-ar"))
            .current_dir(&scratch)
            .arg("x")
            .arg(place.join(core))
            .arg(TYPES_FILE),
    )?;
    let has = symbols(place, &[format!("{PLACE}/{TYPES_FILE}")])?.has;
    let types = wanted
        .iter()
        .filter(|name| name.contains(TYPES) && has.contains(*name));
    let own = format!("{PLACE}/{OWN_TYPES}");
    check(
        Command::new(tool("ld.lld"))
            .current_dir(place)
            .args(["-r", "--gc-sections"])
            .args(types.flat_map(|name| ["-u", name.as_str()]))
            .arg(&file)
            .args(["-o", &own]),
    )?;
    fs::remove_file(file)?;
    let Symbols { has, wants, .. } = symbols(place, &[own])?;
    let mut twice = has
        .intersection(wanted)
        .filter(|name| shared.contains(*name));
    match twice.find(|name| !name.contains(TYPES)) {
        Some(name) => Err(format!("{name} would be there twice").into()),
        None => Ok(wants),
    }
}

/// The arguments for a program that uses the library.
pub fn arguments(name: &str) -> String {
    format!("{PLACE}/{name}")
}

/// Names in files for the linker.
#[derive(Default)]
struct Symbols {
    has: BTreeSet<String>,
    /// Those of `has` that aren't from headers, which many files have a copy of.
    own: BTreeSet<String>,
    wants: BTreeSet<String>,
}

fn symbols(place: &Path, files: &[String]) -> Result<Symbols> {
    let mut symbols = Symbols::default();
    // There is a limit for how long arguments can be.
    for files in files.chunks(100) {
        let result = Command::new(tool("llvm-nm"))
            .current_dir(place)
            .args(["--extern-only", "--no-demangle", "--format=posix"])
            .args(files)
            .output()?;
        if !result.status.success() {
            return Err("llvm-nm failed".into());
        }
        for line in String::from_utf8(result.stdout)?.lines() {
            let mut words = line.split(' ');
            if let (Some(name), Some(kind)) = (words.next(), words.next()) {
                let name = name.to_owned();
                if matches!(kind, "U" | "w" | "v") {
                    symbols.wants.insert(name);
                    continue;
                }
                if !matches!(kind, "W" | "V" | "u") {
                    symbols.own.insert(name.clone());
                }
                symbols.has.insert(name);
            }
        }
    }
    Ok(symbols)
}

#[cfg(test)]
mod tests {
    use super::is_shared;

    #[test]
    fn plugins_and_parts_of_programs_stay_out() {
        assert!(is_shared("objects/target/qt/1/minux/lib/libQt6Core.a"));
        assert!(is_shared(
            "objects/target/qt/1/kde/root/usr/lib/libKF6KIOCore.a"
        ));
        assert!(is_shared("objects/1/konsole.dir/user/kde/glue/bus.cpp.o"));
        assert!(!is_shared("objects/target/qt/1/kde/kwin/lib/libkwin.a"));
        assert!(!is_shared(
            "objects/1/minux/plugins/platforms/libQt6Thing.a"
        ));
        assert!(!is_shared("objects/1/minux/lib/libQt6Core.o"));
    }
}
