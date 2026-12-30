//! Finished builds of Qt's, KDE's and GTK's programs, so that nobody has to compile those.
//!
//! GitHub makes one after every change to `main` that needs it, see
//! `.github/workflows/prebuilt.yml`. The name of a build has a hash of everything that it's
//! made from, so a build either fits exactly or isn't there, and then it gets built here.
//!
//! What's inside isn't linked yet, because Minux's own libraries change all the time and
//! are quick to build. Instead, there is everything that each program is linked from, and
//! the arguments for the linker. So a change in the C library's code, but not in its
//! headers, still takes only seconds.
//!
//! Tools for this computer aren't in there: only building needs them.

use crate::{Result, check, clang, entries, fish::output, gtk, kde, keys, lxqt, qt, root};
use build_c::clang::{LLVM_VERSION, RELEASE, VARIABLE, tool};
use sha2::{Digest, Sha256};
use signed::{About, Statement};
use std::{
    collections::BTreeSet,
    env, fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
};

/// Where the builds are, and the sources that they're made from.
const SERVER: &str = "https://github.com/luohoa97/Minux2/releases/download";
const TAG: &str = "prebuilt";

/// The public half of the key that signs them. Only GitHub has the other one, and only
/// gives it to the workflow on `main`.
const KEY: &str = include_str!("../prebuilt.pub");

/// Set this to build everything here.
const COMPILE: &str = "MINUX_COMPILE";

/// Set this to a directory that gets a copy of every download.
pub const KEEP: &str = "MINUX_KEEP_DOWNLOADS";

/// Part of every hash. Change it if older builds can't be used any more.
const FORMAT: &str = "1";

/// Programs that get built together.
pub struct Group {
    pub name: &'static str,
    /// What people call it.
    title: &'static str,
    /// Everything in the repository that it's made from, besides the sysroot.
    inputs: &'static [&'static str],
    /// Files in there that only matter for the image, which gets made here.
    left_out: &'static [&'static str],
    /// How it gets built.
    code: &'static [&'static str],
    contents: fn() -> Result<Contents>,
}

/// What a finished build has.
pub struct Contents {
    /// Where all of it is.
    pub place: PathBuf,
    /// The files and directories in there that images need.
    pub files: Vec<String>,
    /// Where the programs get installed, and the directory that Ninja builds each in.
    pub programs: Vec<(String, PathBuf)>,
    /// Where the build finds its own programs, which come before those of this computer.
    pub path: Vec<PathBuf>,
}

const QT: &[&str] = &[
    "user/qt",
    // For `wayland-scanner`, which writes code.
    "user/libwayland",
    "user/expat",
];

pub const ALL: &[&Group] = &[&KDE, &LXQT, &GTK];

pub const KDE: Group = Group {
    name: "kde",
    title: "KDE",
    inputs: &[
        QT[0],
        QT[1],
        QT[2],
        "user/kde",
        "user/lxqt/glue/messages.c",
        "user/lxqt/source/wayland-protocols",
        "user/wlroots/other",
    ],
    left_out: &["user/kde/files"],
    code: &[
        include_str!("qt.rs"),
        include_str!("kde.rs"),
        include_str!("kde/packages.rs"),
    ],
    contents: kde::contents,
};

pub const LXQT: Group = Group {
    name: "lxqt",
    title: "LXQt",
    inputs: &[
        QT[0],
        QT[1],
        QT[2],
        "user/lxqt",
        "user/programs",
        "user/gtk",
        "user/zlib/source",
    ],
    left_out: &["user/lxqt/files", ".needs", "/about"],
    code: &[
        include_str!("qt.rs"),
        include_str!("lxqt.rs"),
        include_str!("programs.rs"),
        include_str!("gtk.rs"),
    ],
    contents: lxqt::contents,
};

pub const GTK: Group = Group {
    name: "gtk",
    title: "GTK",
    inputs: &[
        QT[1],
        QT[2],
        "user/gtk",
        "user/lxqt/glue/messages.c",
        "user/zlib/source",
    ],
    left_out: &[".needs"],
    code: &[include_str!("qt.rs"), include_str!("gtk.rs")],
    contents: gtk::contents,
};

/// Finds a group by its name.
pub fn group(name: &str) -> Result<&'static Group> {
    let found = ALL.iter().find(|group| group.name == name);
    Ok(found.ok_or_else(|| format!("there is no group {name}"))?)
}

/// Returns a directory like the one that `build` makes, with what images need. Downloads
/// it if there is a finished build, and calls `build` otherwise.
pub fn get(group: &Group, build: impl FnOnce() -> Result<PathBuf>) -> Result<PathBuf> {
    // Another compiler makes something else.
    let is_set = |name| env::var_os(name).is_some_and(|value| !value.is_empty());
    if is_set(COMPILE) || is_set(VARIABLE) || KEY.trim().is_empty() {
        return build();
    }
    let sysroot = qt::sysroot()?;
    let name = file_name(group, &sysroot)?;
    let all = root().join("target/prebuilt");
    let place = all.join(&name);
    if !place.exists() {
        // Something that isn't signed is an error, so that it doesn't look like a slow day.
        if !download(group, &name, &all)? {
            println!(
                "There is no finished build of {} for these sources, so it gets compiled \
                     here. GitHub makes one after each merge, which can take two hours. \
                     Stop this with Ctrl-C if you'd rather wait: \
                     https://github.com/luohoa97/Minux2/actions/workflows/prebuilt.yml",
                group.title
            );
            return build();
        }
    }
    link(&place, &sysroot)?;
    Ok(place)
}

/// The name of the build that fits what is here now.
pub fn current_name(group: &Group) -> Result<String> {
    file_name(group, &qt::sysroot()?)
}

fn file_name(group: &Group, sysroot: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    let mut add = |name: &str, contents: &[u8]| {
        // With the lengths, nothing can move from one to the next unnoticed.
        for part in [name.as_bytes(), contents] {
            hash.update((part.len() as u64).to_le_bytes());
            hash.update(part);
        }
    };
    add("format", FORMAT.as_bytes());
    add("clang", format!("{RELEASE} {LLVM_VERSION}").as_bytes());
    for code in group.code {
        add("code", code.as_bytes());
    }
    let root = root();
    let here = root.to_str().ok_or("the path isn't UTF-8")?;
    let mut files = entries(sysroot)?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    for file in files {
        // Meson's settings have the whole path.
        let contents = file.contents.unwrap_or_default();
        let contents = match String::from_utf8(contents) {
            Ok(text) => text.replace(here, "").into_bytes(),
            Err(error) => error.into_bytes(),
        };
        // Builds look which libraries are there.
        let is_library = is_library(&file.path);
        add(&file.path, if is_library { b"" } else { &contents });
    }
    for input in group.inputs {
        let path = root.join(input);
        if path.is_file() {
            add(input, &fs::read(path)?);
            continue;
        }
        let mut files = entries(&path)?;
        files.sort_by(|a, b| a.path.cmp(&b.path));
        for file in files {
            let path = format!("{input}/{}", file.path);
            let is_left_out = |part: &&str| path.starts_with(*part) || path.ends_with(*part);
            if let Some(contents) = file.contents
                && !group.left_out.iter().any(is_left_out)
            {
                add(&path, &contents);
            }
        }
    }
    let hash = format!("{:x}", hash.finalize());
    Ok(format!("{}-{}", group.name, &hash[..32]))
}

/// Whether a file of the sysroot only matters for the linker.
fn is_library(path: &str) -> bool {
    path.ends_with(".a") || path == "lib/minux.ld"
}

/// Downloads a build into `all`, and checks it before anything else looks at it. Returns
/// whether there was one that this computer could reach.
fn download(group: &Group, name: &str, all: &Path) -> Result<bool> {
    fs::create_dir_all(all)?;
    let signature = all.join("signature");
    let archive = all.join("archive");
    let get = |file: &str, to: &Path, more: &[&str]| {
        Command::new("curl")
            .args(["-fL", "--retry", "3", "--connect-timeout", "20"])
            .args(["--speed-time", "20", "--speed-limit", "1000"])
            .args(more)
            .arg("-o")
            .arg(to)
            .arg(format!("{SERVER}/{TAG}/{file}"))
            .status()
    };
    if !get(&format!("{name}.sig"), &signature, &["-s"])?.success() {
        return Ok(false);
    }
    println!("Downloading {}, which GitHub built", group.title);
    if !get(&format!("{name}.tar.xz"), &archive, &["-#"])?.success() {
        // The oldest ones go away at some point.
        return Ok(false);
    }
    let key = signed::from_hex(KEY.trim()).ok_or("xtask/prebuilt.pub makes no sense")?;
    check_signature(&key, name, &fs::read_to_string(&signature)?, &archive)?;

    let new = all.join("new");
    if new.exists() {
        fs::remove_dir_all(&new)?;
    }
    fs::create_dir(&new)?;
    check(
        Command::new("tar")
            .arg("-xf")
            .arg(&archive)
            .arg("-C")
            .arg(&new),
    )?;
    // Older ones of the same programs only take space.
    let start = format!("{}-", group.name);
    for entry in fs::read_dir(all)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(&start) {
            fs::remove_dir_all(entry.path())?;
        }
    }
    fs::rename(new, all.join(name))?;
    fs::remove_file(archive)?;
    fs::remove_file(signature)?;
    Ok(true)
}

/// Whether this is the archive that was signed, and under this name.
fn check_signature(key: &signed::Key, name: &str, text: &str, archive: &Path) -> Result<()> {
    let statement = Statement::signed_by(key, About::Build, text)
        .map_err(|refusal| format!("the finished build can't be used: {refusal}"))?;
    if statement.title != name || statement.hash != hash_file(archive)? {
        return Err("the finished build can't be used: its signature is for another one".into());
    }
    Ok(())
}

fn hash_file(path: &Path) -> Result<[u8; 32]> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        match file.read(&mut buffer)? {
            0 => return Ok(hash.finalize().into()),
            length => hash.update(&buffer[..length]),
        }
    }
}

/// Has a line for each program: its name and where it goes.
const LIST: &str = "links/list";

/// Links the programs with Minux's own libraries, unless that's done.
fn link(place: &Path, sysroot: &Path) -> Result<()> {
    // The arguments call it that.
    let here = place.join("sysroot");
    if fs::read_link(&here).ok().as_deref() != Some(sysroot) {
        if here.is_symlink() {
            fs::remove_file(&here)?;
        }
        std::os::unix::fs::symlink(sysroot, &here)?;
    }
    let mut newest = fs::metadata(sysroot.join("lib/libc.a"))?.modified()?;
    for entry in fs::read_dir(sysroot.join("lib"))? {
        newest = newest.max(entry?.metadata()?.modified()?);
    }
    let list = fs::read_to_string(place.join(LIST))?;
    for line in list.lines() {
        let (name, path) = line
            .split_once(' ')
            .ok_or("the list of programs is wrong")?;
        let program = place.join(path);
        let is_new =
            |path: &Path| Ok::<_, std::io::Error>(fs::metadata(path)?.modified()? > newest);
        if program.exists() && is_new(&program)? {
            continue;
        }
        println!("Linking {name}");
        if let Some(directory) = program.parent() {
            fs::create_dir_all(directory)?;
        }
        // It's only there once it's whole.
        let new = program.with_extension("new");
        check(
            Command::new(tool("ld.lld"))
                .current_dir(place)
                .arg(format!("@links/{name}"))
                .arg("-o")
                .arg(&new),
        )?;
        fs::rename(new, program)?;
    }
    Ok(())
}

/// Builds a group here, and packs it into `directory`, as `NAME.tar.xz`.
pub fn pack(group: &Group, directory: &Path) -> Result<PathBuf> {
    clang::get()?;
    let contents = (group.contents)()?;
    let sysroot = qt::sysroot()?;
    let name = file_name(group, &sysroot)?;
    let place = root().join("target/prebuilt-new");
    if place.exists() {
        fs::remove_dir_all(&place)?;
    }
    fs::create_dir_all(place.join("links"))?;
    let programs: BTreeSet<_> = contents
        .programs
        .iter()
        .map(|(path, _)| contents.place.join(path))
        .collect();
    for path in &contents.files {
        let from = contents.place.join(path);
        if from.is_dir() {
            for file in entries(&from)? {
                // The programs come from the linker.
                if !programs.contains(&from.join(&file.path)) {
                    put(&place.join(path).join(file.path), file.contents.as_deref())?;
                }
            }
        } else {
            put(&place.join(path), Some(&fs::read(&from)?))?;
        }
    }
    let mut list = String::new();
    for (path, build) in &contents.programs {
        let name = Path::new(path).file_name().unwrap_or_default();
        let name = name.to_str().ok_or("a program's name isn't UTF-8")?;
        println!("Collecting what {name} is linked from");
        collect(name, build, &contents.path, &place)?;
        list += &format!("{name} {path}\n");
    }
    fs::write(place.join(LIST), list)?;
    // For people who want to build it themselves.
    let mut git = Command::new("git");
    let commit = output(git.args(["rev-parse", "HEAD"]).current_dir(root()))?;
    fs::write(place.join("COMMIT"), commit)?;
    fs::write(place.join("SOURCES"), sources()?)?;

    // Others must get the same programs as this computer.
    link(&place, &sysroot)?;
    for (path, _) in &contents.programs {
        let (ours, theirs) = (contents.place.join(path), place.join(path));
        if hash_file(&ours)? != hash_file(&theirs)? {
            return Err(format!("{path} is another program after linking it again").into());
        }
        fs::remove_file(theirs)?;
    }
    fs::remove_file(place.join("sysroot"))?;

    fs::create_dir_all(directory)?;
    let archive = fs::canonicalize(directory)?.join(format!("{name}.tar.xz"));
    check(
        Command::new("tar")
            .args(["--sort=name", "--owner=0", "--group=0", "--numeric-owner"])
            .args(["--mtime=@1", "-I", "xz -T0", "-cf"])
            .arg(&archive)
            .arg("-C")
            .arg(&place)
            .arg("."),
    )?;
    Ok(archive)
}

fn put(path: &Path, contents: Option<&[u8]>) -> Result<()> {
    match (contents, path.parent()) {
        (None, _) => fs::create_dir_all(path)?,
        (Some(contents), directory) => {
            if let Some(directory) = directory {
                fs::create_dir_all(directory)?;
            }
            fs::write(path, contents)?;
        }
    }
    Ok(())
}

/// Lets Ninja link a program once more, and keeps everything that the linker read, except
/// for the sysroot.
fn collect(name: &str, build: &Path, path: &[PathBuf], place: &Path) -> Result<()> {
    let ninja = qt::ninja()?;
    let run = |arguments: &[&str], reproduce: Option<&Path>| -> Result<String> {
        let mut command = Command::new(&ninja);
        command.arg("-C").arg(build).args(arguments);
        let mut path = path.to_vec();
        path.extend(tool("clang").parent().map(Path::to_path_buf));
        path.extend(env::split_paths(&env::var_os("PATH").unwrap_or_default()));
        command.env("PATH", env::join_paths(path)?);
        // As in the build itself.
        command.env("GIT_CEILING_DIRECTORIES", root());
        if let Some(file) = reproduce {
            command.env("LLD_REPRODUCE", file);
        }
        let output = command.output()?;
        let text = String::from_utf8_lossy(&output.stdout).into_owned();
        match output.status.success() {
            true => Ok(text),
            false => Err(format!("ninja failed in {}: {text}", build.display()).into()),
        }
    };
    let targets = run(&["-t", "targets", "all"], None)?;
    let target = targets.lines().find_map(|line| {
        let (path, rule) = line.rsplit_once(": ")?;
        // CMake's and Meson's names for it.
        let links = rule.contains("EXECUTABLE_LINKER") || rule.ends_with("_LINKER");
        (links && Path::new(path).file_name()? == name).then_some(path)
    });
    let target = target.ok_or_else(|| format!("Ninja doesn't know how to link {name}"))?;
    let program = build.join(target);
    let old = hash_file(&program)?;
    let bundle = root().join("target/prebuilt-link.tar");
    fs::remove_file(&program)?;
    run(&[target], Some(&bundle))?;
    if hash_file(&program)? != old {
        return Err(format!("{name} isn't the same after linking it twice").into());
    }

    let here = root();
    let here = here.strip_prefix("/")?;
    let mut bundle_files = tar::Archive::new(fs::File::open(&bundle)?);
    for file in bundle_files.entries()? {
        let mut file = file?;
        let path = file.path()?.into_owned();
        // The first part is the name of the bundle.
        let path: PathBuf = path.components().skip(1).collect();
        let Ok(inside) = path.strip_prefix(here) else {
            let mut text = String::new();
            match path.to_str() {
                Some("response.txt") => {
                    file.read_to_string(&mut text)?;
                    fs::write(place.join("links").join(name), arguments(&text, here)?)?;
                }
                Some("version.txt") => {}
                _ => {
                    let path = path.display();
                    return Err(format!("{name} has /{path} in it, which others don't have").into());
                }
            }
            continue;
        };
        let to = place.join("objects").join(inside);
        if !inside.starts_with(SYSROOT) && !to.exists() {
            if let Some(directory) = to.parent() {
                fs::create_dir_all(directory)?;
            }
            std::io::copy(&mut file, &mut fs::File::create(to)?)?;
        }
    }
    fs::remove_file(bundle)?;
    Ok(())
}

/// Where the sysroot is in this repository.
const SYSROOT: &str = "target/qt/sysroot";

/// Changes the linker's arguments so that they fit any place.
fn arguments(text: &str, here: &Path) -> Result<String> {
    let here = here.to_str().ok_or("the path isn't UTF-8")?;
    let text = text
        .replace(&format!("{here}/{SYSROOT}"), "sysroot")
        .replace(&format!("{here}/"), "objects/");
    let lines = text.lines().filter(|line| !line.starts_with("--chroot"));
    Ok(lines.map(|line| format!("{line}\n")).collect())
}

/// Signs an archive that [`pack`] made, and returns the path of the signature.
pub fn sign(archive: &Path, key: &Path) -> Result<PathBuf> {
    let private = keys::read_private(key)?;
    let name = archive.file_name().and_then(|name| name.to_str());
    let name = name.and_then(|name| name.strip_suffix(".tar.xz"));
    let statement = Statement {
        title: name.ok_or("the archive has to be called NAME.tar.xz")?,
        // The name says already which one it is.
        number: 0,
        hash: hash_file(archive)?,
    };
    let text = statement.sign_as(About::Build, &private);
    let path = archive.with_file_name(format!("{}.sig", statement.title));
    fs::write(&path, text.ok_or("the name has several lines")?)?;
    Ok(path)
}

/// Keeps a copy of something that was downloaded, if [`KEEP`] says so. Whoever gets a
/// finished build can also get what it was made from.
pub fn keep(archive: &Path, url: &str, sha256: &str) -> Result<()> {
    let Some(directory) = env::var_os(KEEP).filter(|value| !value.is_empty()) else {
        return Ok(());
    };
    let directory = PathBuf::from(directory);
    fs::create_dir_all(&directory)?;
    let name = url.rsplit('/').next().unwrap_or_default();
    // GitHub changes other characters.
    let fits = |c: char| c.is_ascii_alphanumeric() || ".-_".contains(c);
    let name: String = name
        .chars()
        .map(|c| if fits(c) { c } else { '.' })
        .collect();
    let name = format!("{}-{name}", &sha256[..16]);
    fs::copy(archive, directory.join(&name))?;
    let mut list = fs::File::options()
        .create(true)
        .append(true)
        .open(directory.join(SOURCES))?;
    writeln!(list, "{name} {sha256} {url}")?;
    Ok(())
}

/// Has a line for each download: the name of the copy, its SHA-256 and where it's from.
const SOURCES: &str = "list";

/// That list, if there is one.
fn sources() -> Result<String> {
    let directory = env::var_os(KEEP).map(PathBuf::from);
    let list = directory.map(|directory| directory.join(SOURCES));
    match list.filter(|list| list.exists()) {
        Some(list) => Ok(fs::read_to_string(list)?),
        None => Ok(String::new()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_fit_any_place() {
        let text = "--chroot .\n-T home/me/minux/target/qt/sysroot/lib/minux.ld\n\
            home/me/minux/target/qt/1/a.o\n-lc\n";
        let expected = "-T sysroot/lib/minux.ld\nobjects/target/qt/1/a.o\n-lc\n";
        assert_eq!(
            arguments(text, Path::new("home/me/minux")).unwrap(),
            expected
        );
    }

    #[test]
    fn takes_only_the_archive_that_was_signed() {
        let directory = env::temp_dir().join(format!("prebuilt-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let archive = directory.join("kde-1.tar.xz");
        fs::write(&archive, "one").unwrap();
        let private = directory.join("key");
        fs::write(&private, keys::private_text(&[1; 32])).unwrap();
        let text = fs::read_to_string(sign(&archive, &private).unwrap()).unwrap();
        let key = signed::public_key(&[1; 32]);
        assert!(check_signature(&key, "kde-1", &text, &archive).is_ok());
        assert!(check_signature(&key, "kde-2", &text, &archive).is_err());
        let other = signed::public_key(&[2; 32]);
        assert!(check_signature(&other, "kde-1", &text, &archive).is_err());
        fs::write(&archive, "two").unwrap();
        assert!(check_signature(&key, "kde-1", &text, &archive).is_err());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn inputs_exist() {
        for group in ALL {
            for input in group.inputs {
                assert!(root().join(input).exists(), "{input}");
            }
        }
    }
}
