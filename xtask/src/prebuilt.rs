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
//! If there is only one that was made with older headers of the C library, but nothing that
//! was in those has changed since, then that one fits too. See [`headers`].
//!
//! Tools for this computer aren't in there: only building needs them.

use crate::{Result, bundle, check, clang, entries, fish::output, gtk, kde, keys, lxqt, qt, root};
use build_c::{
    clang::{LLVM_VERSION, RELEASE, VARIABLE, tool},
    headers,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use signed::{About, Statement};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsStr,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

/// Where the builds are, and the sources that they're made from.
const SERVER: &str = "https://github.com/luohoa97/Minux2/releases/download";
const TAG: &str = "prebuilt";

/// The public half of the key that signs them. Only GitHub has the other one, and only
/// gives it to the workflow on `main`.
const KEY: &str = include_str!("../prebuilt.pub");

/// Set this to build everything here, or to `never` for an error if there is no finished
/// build.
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

pub const ALL: &[&Group] = &[&KDE, &HATPAKS, &LXQT, &GTK];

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
    left_out: &["user/kde/files", "user/kde/programs"],
    code: &[
        include_str!("qt.rs"),
        include_str!("kde.rs"),
        include_str!("kde/packages.rs"),
    ],
    contents: kde::contents,
};

/// Programs for hatpaks. Its name can't start like that of another group with a `-`.
pub const HATPAKS: Group = Group {
    name: "hatpaks",
    title: "KDE's programs for hatpaks",
    inputs: &[
        QT[0],
        QT[1],
        QT[2],
        "user/kde",
        "user/lxqt/glue/messages.c",
        "user/lxqt/source/wayland-protocols",
        "user/wlroots/other",
        "recipes/gmp",
        "recipes/mpfr",
        "recipes/mpc",
        "recipes/ffmpeg",
        "recipes/nasm",
        "recipes/x264",
    ],
    left_out: &["user/kde/files", ".needs", "/about"],
    code: &[
        include_str!("qt.rs"),
        include_str!("kde.rs"),
        include_str!("kde/packages.rs"),
        include_str!("kde/programs.rs"),
    ],
    contents: kde::programs::contents,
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
    let never = env::var_os(COMPILE).is_some_and(|value| value == "never");
    if (is_set(COMPILE) && !never) || is_set(VARIABLE) || KEY.trim().is_empty() {
        return build();
    }
    let sysroot = qt::sysroot()?;
    let name = file_name(group, &sysroot)?;
    let all = root().join("target/prebuilt");
    let place = all.join(&name);
    // Something that isn't signed is an error, so that it doesn't look like a slow day.
    if place.exists() || download(group, &name, &all)? {
        let headers = libc_headers(&sysroot)?;
        remember(&place, &Near { name, headers })?;
        link(group, &place, &sysroot)?;
        return Ok(place);
    }
    if let Some(near) = near(group, &sysroot, &all)? {
        let place = all.join(&near.name);
        if place.exists() || download(group, &near.name, &all)? {
            println!(
                "Using the last finished build of {}. Since then, the C library's headers \
                 only got more in them.",
                group.title
            );
            remember(&place, &near)?;
            link(group, &place, &sysroot)?;
            return Ok(place);
        }
    }
    if ANY.load(Ordering::Relaxed) {
        return last(group, &sysroot, &all);
    }
    if never {
        return Err(format!("there is no finished build of {}", group.title).into());
    }
    println!(
        "There is no finished build of {} for these sources yet, so it gets compiled here, \
         which can take more than an hour. {} You can stop this with Ctrl-C and wait for \
         that: https://github.com/luohoa97/Minux2/actions/workflows/prebuilt.yml\n\
         `cargo xtask run {} --no-build` takes the last finished one instead.",
        group.title,
        if is_github_building() {
            "GitHub is making finished builds at the moment."
        } else {
            "GitHub makes one after each merge into main."
        },
        group.name
    );
    build()
}

/// Whether a finished build of other sources is fine too.
static ANY: AtomicBool = AtomicBool::new(false);

/// From now on, takes the last finished build instead of compiling, even if the sources of
/// its programs are others now.
pub fn use_last() {
    ANY.store(true, Ordering::Relaxed);
}

/// The newest finished build, whatever it was made from. It still gets the C library that
/// is here, so it fits this kernel and these services.
fn last(group: &Group, sysroot: &Path, all: &Path) -> Result<PathBuf> {
    let title = group.title;
    let near = match read_near(group, &last_name(group), all)? {
        Some(near) => near,
        // Perhaps there is one from before, and only the internet is missing.
        None => remembered(group, all)?.ok_or_else(|| {
            format!(
                "there is no finished build of {title} yet. GitHub makes them: \
                 https://github.com/luohoa97/Minux2/actions/workflows/prebuilt.yml"
            )
        })?,
    };
    if !fits(&near, sysroot)? {
        return Err(format!(
            "the last finished build of {title} can't work with this system, because \
             something in the C library's headers is different now. It takes a new build"
        )
        .into());
    }
    let place = all.join(&near.name);
    if !place.exists() && !download(group, &near.name, all)? {
        return Err(format!("the last finished build of {title} can't be downloaded").into());
    }
    println!(
        "Using the last finished build of {title}, without what changed in its sources since. \
         Everything else is from here."
    );
    remember(&place, &near)?;
    link(group, &place, sysroot)?;
    if group.name == KDE.name {
        stand_in(&place)?;
    }
    Ok(place)
}

/// What the last finished build of KDE doesn't have yet.
#[derive(Clone, Default)]
pub struct Missing {
    /// The names that the build gives its programs.
    pub programs: BTreeSet<String>,
    /// Below `/usr`.
    pub files: Vec<&'static str>,
    /// Settings that a program can't take yet, with the program.
    settings: Vec<(&'static str, &'static str)>,
    /// KDE's own window that asks whether a program may do something.
    question: bool,
}

static MISSING: Mutex<Option<Missing>> = Mutex::new(None);

/// Services whose program has another name in KDE's build, because files that load with the
/// kernel have short names.
const SHORT_NAMES: &[(&str, &str)] = &[
    ("logout-prompt", "ksmserver-logout-greeter"),
    ("file-window", "xdg-desktop-portal-kde"),
];

/// The single files that [`kde::parts`] takes. It leaves out directories that aren't there.
const FILES: &[&str] = &["share/kglobalaccel/org.kde.krunner.desktop"];

/// Settings in the list of services that only work if a library is in the program: the program,
/// the library, the setting. In a session of KDE, Qt crashes KWin without KDE's theme.
const NEED_LIBRARY: &[(&str, &str, &str)] = &[
    (
        "kwin_wayland",
        "libKDEPlasmaPlatformTheme6.a",
        "KDE_FULL_SESSION",
    ),
    (
        "kwin_wayland",
        "libKDEPlasmaPlatformTheme6.a",
        "KDE_SESSION_VERSION",
    ),
];

/// The property that its question has since KWin keeps that in front, in our patch.
const CAREFUL: &str = "careful";

/// What the service `ask-permission` has in the list of KDE and not elsewhere, and the other way
/// round. With the second, it draws the question itself.
const DESKTOP_ASKS: &[&str] = &[
    "use bus bus",
    "bus talk org.freedesktop.impl.portal.desktop.kde.questions",
];
/// Behind which line each of these goes. It knows its directories by their place.
const ASKS_ITSELF: &[(&str, &str)] = &[
    (
        "program ask-permission",
        "use compositor compositor\nenv XDG_RUNTIME_DIR /var/run\n",
    ),
    (
        "log",
        "directory /usr/share/fonts read\ndirectory /etc/fonts read\n",
    ),
];

/// The same services, where the question whether a program may do something doesn't need KDE.
fn without_question(services: &str) -> String {
    let mut kept = String::new();
    let mut service = "";
    for line in services.lines() {
        service = line.strip_prefix("service ").unwrap_or(service);
        if service == "ask-window" || service == "ask-permission" && DESKTOP_ASKS.contains(&line) {
            continue;
        }
        kept += match line {
            "prompts ask-window" => "prompts ask-permission",
            _ => line,
        };
        kept.push('\n');
        let more = ASKS_ITSELF.iter().find(|(after, _)| *after == line);
        if let Some((_, more)) = more
            && service == "ask-permission"
        {
            kept += more;
        }
    }
    kept
}

/// Without these, there is no desktop.
const ALWAYS: &[&str] = &[
    "links/dolphin",
    "links/konsole",
    "links/kwin_wayland",
    "links/plasmashell",
    "mime-types.xml",
    "root/etc/xdg/menus",
    "root/usr/lib/qml",
];

/// What KDE's build calls the program that init or the launcher knows by this name.
fn long_name(name: &str) -> &str {
    let long = SHORT_NAMES.iter().find(|(short, _)| *short == name);
    long.map_or(name, |(_, long)| long)
}

impl Missing {
    /// Whether the program that init loads or the launcher starts by this name is missing.
    pub fn has(&self, name: &str) -> bool {
        self.programs.contains(long_name(name))
    }

    /// Forgets about programs that aren't KDE's.
    pub fn keep_only(&mut self, programs: &[&str]) {
        let programs: BTreeSet<_> = programs.iter().map(|name| long_name(name)).collect();
        self.programs
            .retain(|name| programs.contains(name.as_str()));
    }

    /// A list of services without those whose program is missing, and without settings that
    /// the others can't take yet.
    pub fn leave_out(&self, services: &str) -> Result<String> {
        let ours;
        let services = if self.question || self.has("file-window") {
            ours = without_question(services);
            &ours
        } else {
            services
        };
        let mut storage = service_list::Storage::new();
        let all = service_list::parse(services, &mut storage)
            .map_err(|problem| format!("the list of services has a mistake in {problem}"))?;
        let gone: Vec<_> = all
            .iter()
            .filter(|service| service.loaded.is_some_and(|program| self.has(program)))
            .map(|service| service.name)
            .collect();
        let mut kept = String::new();
        let mut is_gone = false;
        let mut program = None;
        for line in services.lines() {
            if let Some(name) = line.strip_prefix("service ") {
                is_gone = gone.contains(&name);
                let service = all.iter().find(|service| service.name == name);
                program = service.and_then(|service| service.loaded).map(long_name);
            }
            let setting = line.strip_prefix("env ");
            let setting = setting.and_then(|rest| rest.split(' ').next());
            let is_too_new = self
                .settings
                .iter()
                .any(|&(of, name)| program == Some(of) && setting == Some(name));
            if is_too_new {
                continue;
            }
            // The rights that others give it.
            let allowed = line.strip_prefix("allow ");
            let allowed = allowed.and_then(|rest| rest.split(' ').next());
            if !is_gone && !allowed.is_some_and(|name| gone.contains(&name)) {
                kept += line;
                kept.push('\n');
            }
        }
        service_list::parse(&kept, &mut service_list::Storage::new()).map_err(|problem| {
            let gone = gone.join(", ");
            format!("the services don't work without {gone}: {problem}")
        })?;
        Ok(kept)
    }
}

/// The program that a needs file is for.
pub fn program_of<'a>(name: &'a str, needs: &'a str) -> &'a str {
    let mut lines = needs.lines();
    lines
        .find_map(|line| line.strip_prefix("program "))
        .unwrap_or(name)
}

/// Whoever packs KDE takes everything that a new build has, so something else takes the place
/// of each thing that isn't there. [`missing`] says what to throw away again.
fn stand_in(place: &Path) -> Result<()> {
    for path in ALWAYS {
        let path = place.join(path);
        if !path.exists() {
            return Err(format!("the finished build of KDE has no {}", path.display()).into());
        }
    }
    let mut programs = BTreeSet::new();
    for entry in fs::read_dir(root().join("user/kde/files/usr/share/needs"))? {
        let path = entry?.path();
        if let Some(name) = path.file_stem().and_then(OsStr::to_str) {
            let needs = fs::read_to_string(&path)?;
            programs.insert(program_of(name, &needs).to_owned());
        }
    }
    // Minux's own services are here too, until [`Missing::keep_only`].
    let services = kde::SERVICES.lines();
    for name in services.filter_map(|line| line.strip_prefix("program ")) {
        programs.insert(long_name(name).to_owned());
    }
    programs.retain(|name| !place.join("links").join(name).exists());
    for name in &programs {
        let program = place.join("root/usr/bin").join(name);
        if program.exists() || program.is_symlink() {
            fs::remove_file(&program)?;
        }
        std::os::unix::fs::symlink("dolphin", program)?;
    }
    let mut files = Vec::new();
    for &file in FILES {
        let path = place.join("root/usr").join(file);
        // An empty one is from the last time.
        if !fs::metadata(&path).is_ok_and(|found| found.len() > 0) {
            put(&path, Some(&[]))?;
            files.push(file);
        }
    }
    let mut settings = Vec::new();
    for &(program, library, setting) in NEED_LIBRARY {
        let link = place.join("links").join(program);
        if !fs::read_to_string(link)?.contains(library) {
            settings.push((program, setting));
        }
    }
    let window = fs::read(place.join("root/usr/bin").join(long_name("file-window")))?;
    // Qt's strings have two bytes for each of these letters.
    let careful: Vec<u8> = CAREFUL.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let question = !window.windows(careful.len()).any(|part| part == careful);
    *MISSING.lock().unwrap() = Some(Missing {
        programs,
        files,
        settings,
        question,
    });
    Ok(())
}

/// Nothing if this isn't an older build.
pub fn missing() -> Option<Missing> {
    MISSING.lock().unwrap().clone()
}

/// Where a build that was downloaded keeps what [`Near`] says about it.
const HEADERS: &str = "headers.json";

fn remember(place: &Path, near: &Near) -> Result<()> {
    let path = place.join(HEADERS);
    if !path.exists() {
        fs::write(path, serde_json::to_string(near)?)?;
    }
    Ok(())
}

/// The build of this group that was downloaded last. There is only ever one.
fn remembered(group: &Group, all: &Path) -> Result<Option<Near>> {
    if !all.exists() {
        return Ok(None);
    }
    for entry in fs::read_dir(all)? {
        let entry = entry?;
        let name = entry.file_name();
        let is_ours = name
            .to_string_lossy()
            .starts_with(&format!("{}-", group.name));
        let path = entry.path().join(HEADERS);
        if is_ours && path.exists() {
            return Ok(Some(serde_json::from_str(&fs::read_to_string(path)?)?));
        }
    }
    Ok(None)
}

/// Whether GitHub makes builds right now. If it doesn't say so soon, it doesn't matter.
fn is_github_building() -> bool {
    let address = "https://api.github.com/repos/luohoa97/Minux2/actions/workflows/\
                   prebuilt.yml/runs?branch=main&status=in_progress&per_page=1";
    let mut curl = Command::new("curl");
    let answer = output(curl.args(["-fsSL", "--max-time", "5", address]));
    answer
        .ok()
        .and_then(|answer| serde_json::from_str::<serde_json::Value>(&answer).ok())
        .is_some_and(|answer| answer["total_count"].as_u64() > Some(0))
}

/// A build that was made from the same as what is here, except for the headers of the C
/// library.
#[derive(Deserialize, Serialize)]
struct Near {
    name: String,
    /// The C library's headers at that time.
    headers: BTreeMap<String, String>,
}

/// Finds the newest build of the same sources, if it still fits.
fn near(group: &Group, sysroot: &Path, all: &Path) -> Result<Option<Near>> {
    let near = read_near(group, &near_name(group, sysroot)?, all)?;
    Ok(match near {
        Some(near) if fits(&near, sysroot)? => Some(near),
        _ => None,
    })
}

/// Whether the C library's headers still have everything that the build was compiled with.
fn fits(near: &Near, sysroot: &Path) -> Result<bool> {
    let now = libc_headers(sysroot)?;
    Ok(near.headers.iter().all(|(path, old)| {
        now.get(path)
            .is_some_and(|new| headers::only_adds(old, new))
    }))
}

/// Downloads what [`describe`] made, and checks its signature.
fn read_near(group: &Group, title: &str, all: &Path) -> Result<Option<Near>> {
    fs::create_dir_all(all)?;
    let file = all.join("near");
    if !get_file(title, &file, &["-s"])? {
        return Ok(None);
    }
    let text = fs::read_to_string(&file)?;
    fs::remove_file(file)?;
    // It starts with its signature, so that the two can't be from different days.
    let start = text.find("\nsignature ").map(|at| at + 1);
    let end = start.and_then(|start| Some(start + text[start..].find('\n')? + 1));
    let (signature, text) = text.split_at(end.ok_or("the list of headers isn't signed")?);
    let hash = Sha256::digest(text).into();
    check_signature(&public_key()?, title, signature, hash)?;
    let near: Near = serde_json::from_str(text)?;
    if !near.name.starts_with(&format!("{}-", group.name)) || near.name.contains('/') {
        return Err("the list of headers is for something else".into());
    }
    Ok(Some(near))
}

/// The list for the newest build, whatever it was made from.
fn last_name(group: &Group) -> String {
    format!("{}-last.near", group.name)
}

/// The C library's own headers, as they are in the sysroot.
fn libc_headers(sysroot: &Path) -> Result<BTreeMap<String, String>> {
    let mut headers = BTreeMap::new();
    for entry in entries(&root().join("user/libc/include"))? {
        if entry.contents.is_some() {
            let path = format!("include/{}", entry.path);
            let text = fs::read_to_string(sysroot.join(&path))?;
            headers.insert(path, text);
        }
    }
    Ok(headers)
}

/// Writes the files that [`near`] and [`last`] look for into `directory`, without a
/// signature.
pub fn describe(group: &Group, directory: &Path) -> Result<PathBuf> {
    clang::get()?;
    let sysroot = qt::sysroot()?;
    let near = Near {
        name: file_name(group, &sysroot)?,
        headers: libc_headers(&sysroot)?,
    };
    fs::create_dir_all(directory)?;
    let path = directory.join(near_name(group, &sysroot)?);
    let text = serde_json::to_string(&near)?;
    fs::write(&path, &text)?;
    fs::write(directory.join(last_name(group)), text)?;
    Ok(path)
}

fn public_key() -> Result<signed::Key> {
    Ok(signed::from_hex(KEY.trim()).ok_or("xtask/prebuilt.pub makes no sense")?)
}

/// The name of the build that fits what is here now.
pub fn current_name(group: &Group) -> Result<String> {
    file_name(group, &qt::sysroot()?)
}

fn file_name(group: &Group, sysroot: &Path) -> Result<String> {
    let hash = hash_of(group, sysroot, &BTreeSet::new())?;
    Ok(format!("{}-{hash}", group.name))
}

/// The same for every state of the C library's headers.
fn near_name(group: &Group, sysroot: &Path) -> Result<String> {
    let headers = libc_headers(sysroot)?.into_keys().collect();
    let hash = hash_of(group, sysroot, &headers)?;
    Ok(format!("{}-{hash}.near", group.name))
}

/// Stands for everything that a group is made from, except for the files `without` of the
/// sysroot.
fn hash_of(group: &Group, sysroot: &Path, without: &BTreeSet<String>) -> Result<String> {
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
        if without.contains(&file.path) || is_for_shared(&file.path) {
            continue;
        }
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
    Ok(hash[..32].to_owned())
}

/// Whether a file of the sysroot only matters for the linker.
fn is_library(path: &str) -> bool {
    path.ends_with(".a") || path == "lib/minux.ld"
}

/// Whether this is only for shared libraries, which no group has yet.
fn is_for_shared(path: &str) -> bool {
    [
        "etc/x86_64-unknown-minux-library.cfg",
        "etc/x86_64-unknown-minux-modules.cfg",
        "lib/libminux-library.a",
    ]
    .contains(&path)
}

/// Downloads a build into `all`, and checks it before anything else looks at it. Returns
/// whether there was one that this computer could reach.
fn download(group: &Group, name: &str, all: &Path) -> Result<bool> {
    fs::create_dir_all(all)?;
    let signature = all.join("signature");
    let archive = all.join("archive");
    if !get_file(&format!("{name}.sig"), &signature, &["-s"])? {
        return Ok(false);
    }
    println!("Downloading {}, which GitHub built", group.title);
    if !get_file(&format!("{name}.tar.xz"), &archive, &["-#"])? {
        // The oldest ones go away at some point.
        return Ok(false);
    }
    let text = fs::read_to_string(&signature)?;
    check_signature(&public_key()?, name, &text, hash_file(&archive)?)?;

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

/// Downloads a file of the release. Returns whether it's there and this computer can reach it.
fn get_file(file: &str, to: &Path, more: &[&str]) -> Result<bool> {
    let status = Command::new("curl")
        .args(["-fL", "--retry", "3", "--connect-timeout", "20"])
        .args(["--speed-time", "20", "--speed-limit", "1000"])
        .args(more)
        .arg("-o")
        .arg(to)
        .arg(format!("{SERVER}/{TAG}/{file}"))
        .status()?;
    Ok(status.success())
}

/// Whether a file with this hash was signed, and under this name.
fn check_signature(key: &signed::Key, name: &str, text: &str, hash: [u8; 32]) -> Result<()> {
    let statement = Statement::signed_by(key, About::Build, text)
        .map_err(|refusal| format!("the finished build can't be used: {refusal}"))?;
    if statement.title != name || statement.hash != hash {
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
fn link(group: &Group, place: &Path, sysroot: &Path) -> Result<()> {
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
    let programs: Vec<_> = list
        .lines()
        .map(|line| line.split_once(' ').ok_or("the list of programs is wrong"))
        .collect::<std::result::Result<_, _>>()?;
    let links: Vec<_> = programs
        .iter()
        .map(|(name, _)| place.join("links").join(name))
        .collect();
    let has_library = group.name == KDE.name && bundle::link(place, &links)?;
    if has_library {
        newest = newest.max(fs::metadata(place.join(bundle::LIBRARY))?.modified()?);
    }
    for (name, path) in programs {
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
                .arg(if has_library {
                    format!("@{}", bundle::arguments(name))
                } else {
                    format!("@links/{name}")
                })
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
    link(group, &place, &sysroot)?;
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
    let here = format!("{here}/");
    let mut result = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(&here) {
        let (before, after) = rest.split_at(at);
        result.push_str(before);
        rest = &after[here.len()..];
        // CMake puts the whole path of some sources into the name of the object file. That
        // file still has this name in the archive.
        if before.ends_with('/') {
            result.push_str(&here);
        } else if let Some(after) = rest.strip_prefix(SYSROOT) {
            result.push_str("sysroot");
            rest = after;
        } else {
            result.push_str("objects/");
        }
    }
    result.push_str(rest);
    let lines = result.lines().filter(|line| !line.starts_with("--chroot"));
    Ok(lines.map(|line| format!("{line}\n")).collect())
}

/// Signs what [`pack`] or [`describe`] made. An archive gets a file beside it, whose path this
/// returns. The other one gets its signature at the start.
pub fn sign(file: &Path, key: &Path) -> Result<PathBuf> {
    let private = keys::read_private(key)?;
    let name = file.file_name().and_then(|name| name.to_str());
    let name = name.ok_or("the file has no name")?;
    let archive = name.strip_suffix(".tar.xz");
    if archive.is_none() && !name.ends_with(".near") {
        return Err("the file has to be called NAME.tar.xz or NAME.near".into());
    }
    let statement = Statement {
        title: archive.unwrap_or(name),
        // The name says already which one it is.
        number: 0,
        hash: hash_file(file)?,
    };
    let text = statement.sign_as(About::Build, &private);
    let text = text.ok_or("the name has several lines")?;
    if archive.is_some() {
        let path = file.with_file_name(format!("{}.sig", statement.title));
        fs::write(&path, text)?;
        Ok(path)
    } else {
        let list = fs::read_to_string(file)?;
        fs::write(file, text + &list)?;
        Ok(file.to_owned())
    }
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

    /// Every service with a program of KDE's own may be newer than the last finished build.
    #[test]
    fn services_work_without_new_programs() {
        for (name, services) in [
            ("krunner", 1),
            ("ksplashqml", 1),
            ("ksmserver-logout-greeter", 1),
            ("xdg-desktop-portal-kde", 2),
        ] {
            let missing = Missing {
                programs: [name.to_owned()].into(),
                ..Missing::default()
            };
            let kept = missing.leave_out(kde::SERVICES).unwrap();
            let count = |text: &str| text.lines().filter(|l| l.starts_with("service ")).count();
            assert_eq!(count(&kept) + services, count(kde::SERVICES), "{name}");
        }
        let patch = include_str!("../../user/kde/patches/xdg-desktop-portal-kde.patch");
        assert!(patch.contains(&format!("u\"{CAREFUL}\"_s")));
        // With an older one, the question is ours.
        let missing = Missing {
            question: true,
            ..Missing::default()
        };
        let kept = missing.leave_out(kde::SERVICES).unwrap();
        assert!(
            kept.contains("\nprompts ask-permission\n") && !kept.contains("service ask-window")
        );
        assert!(kept.contains("\nservice file-window\n") && !kept.contains("kde.questions"));
        // An older KWin crashes with these.
        let settings = NEED_LIBRARY.iter().map(|&(of, _, setting)| (of, setting));
        let missing = Missing {
            settings: settings.collect(),
            ..Missing::default()
        };
        let kept = missing.leave_out(kde::SERVICES).unwrap();
        let count = |text: &str| text.lines().count();
        assert_eq!(count(&kept) + NEED_LIBRARY.len(), count(kde::SERVICES));
        let nothing = Missing::default().leave_out(kde::SERVICES).unwrap();
        assert_eq!(nothing, kde::SERVICES);
    }

    /// An older build must do without any of them.
    #[test]
    fn knows_the_single_files_of_kde() {
        let code = include_str!("kde.rs");
        let named = code.lines().filter_map(|line| {
            let (_, path) = line.split_once(": &str = \"share/")?;
            path.strip_suffix("\";")
        });
        let named: Vec<_> = named.map(|path| format!("share/{path}")).collect();
        assert_eq!(named, FILES);
    }

    #[test]
    fn arguments_fit_any_place() {
        let text = "--chroot .\n-T home/me/minux/target/qt/sysroot/lib/minux.ld\n\
            home/me/minux/target/qt/1/a.o\n\
            home/me/minux/target/qt/1/a.dir/home/me/minux/user/b.cpp.o\n-lc\n";
        let expected = "-T sysroot/lib/minux.ld\nobjects/target/qt/1/a.o\n\
            objects/target/qt/1/a.dir/home/me/minux/user/b.cpp.o\n-lc\n";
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
        let hash = hash_file(&archive).unwrap();
        assert!(check_signature(&key, "kde-1", &text, hash).is_ok());
        assert!(check_signature(&key, "kde-2", &text, hash).is_err());
        let other = signed::public_key(&[2; 32]);
        assert!(check_signature(&other, "kde-1", &text, hash).is_err());
        fs::write(&archive, "two").unwrap();
        let hash = hash_file(&archive).unwrap();
        assert!(check_signature(&key, "kde-1", &text, hash).is_err());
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
