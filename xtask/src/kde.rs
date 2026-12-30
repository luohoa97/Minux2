//! KDE for Minux, with the Qt from [`crate::qt`]: Plasma's desktop, Dolphin, and SDDM's login
//! screen.
//!
//! The sources are too big for this repository, so they get downloaded. `user/kde/patches`
//! has what Minux changes in them. Each package gets installed into a directory that looks
//! like the root of a system, where the next one finds it.

mod packages;
pub mod programs;

use crate::{
    Entry, Result, bundle, download, entries,
    lxqt::{Parts, below, replace},
    prebuilt,
    qt::{self, Tools},
    root,
};
use build_c::clang::tool;
use packages::{PACKAGES, Package, SHELL, SOURCES};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

/// Where the paths of the packages start.
const SERVER: &str = "https://snapshot.ubuntu.com/ubuntu/20261229T000000Z/";

/// What no package needs here. `find.cmake` skips them if they aren't there.
const LEFT_OUT: &[&str] = &[
    "autotests",
    "coin",
    "dist",
    "doc",
    "docs",
    "examples",
    "po",
    "poqm",
    "tests",
];

/// For every package.
const SETTINGS: &[&str] = &[
    "BUILD_SHARED_LIBS=OFF",
    "CMAKE_INSTALL_PREFIX=/usr",
    "BUILD_DESIGNERPLUGIN=OFF",
    "BUILD_PYTHON_BINDINGS=OFF",
    "BUILD_TESTING=OFF",
    "BUILD_WITH_QT6=ON",
    "KDE_INSTALL_USE_QT_SYS_PATHS=OFF",
    "KF_IGNORE_PLATFORM_CHECK=ON",
    "QT_BUILD_EXAMPLES=OFF",
    "QT_BUILD_TESTS=OFF",
    "QT_GENERATE_SBOM=OFF",
    "QT_QML_NO_CACHEGEN=ON",
    "WITH_X11=OFF",
    // There are no translations yet.
    "GETTEXT_MSGFMT_EXECUTABLE=/bin/false",
    "GETTEXT_MSGMERGE_EXECUTABLE=/bin/false",
];

/// The packages that have programs for this computer, which the build for Minux runs.
const HOST_PACKAGES: &[(&str, &[&str])] = &[
    ("qt6-shadertools", &[]),
    (
        "qt6-declarative",
        &[
            "CMAKE_DISABLE_FIND_PACKAGE_Qt6ShaderTools=ON",
            "CMAKE_DISABLE_FIND_PACKAGE_Qt6ShaderToolsTools=ON",
        ],
    ),
];

const HOST_SETTINGS: &[&str] = &[
    "BUILD_SHARED_LIBS=OFF",
    "CMAKE_BUILD_TYPE=Release",
    "QT_BUILD_EXAMPLES=OFF",
    "QT_BUILD_TESTS=OFF",
    "QT_GENERATE_SBOM=OFF",
    "QT_SKIP_AUTO_PLUGIN_INCLUSION=ON",
];

/// The programs, with the package that each comes from.
const PROGRAMS: &[(&str, &str)] = &[
    ("plasmashell", "plasma-workspace"),
    ("konsole", KONSOLE),
    ("ksmserver-logout-greeter", "plasma-workspace"),
    ("knewstuff-dialog6", "knewstuff-dialog"),
    ("krunner", "krunner"),
    ("ksplashqml", "ksplash"),
    ("dolphin", "dolphin"),
    ("sddm-greeter", "sddm"),
    ("xdg-desktop-portal-kde", "xdg-desktop-portal-kde"),
    ("kwin_wayland", "kwin"),
    ("plasma-emojier", "plasma-emojier"),
    ("kmenuedit", "kmenuedit"),
    ("systemsettings", "systemsettings"),
];

/// The terminal, which LXQt has too. That only needs the packages up to this one.
const KONSOLE: &str = "konsole";

/// What init starts, in place of its own list.
pub const SERVICES: &str = include_str!("../services/kde");

/// What a service of the desktop may do on the bus, as lines for a file of needs.
pub fn bus_lines(service: &str) -> Result<String> {
    let mut lines = SERVICES.lines();
    lines.find(|line| line.strip_prefix("service ") == Some(service));
    let lines = lines.take_while(|line| !line.starts_with("service "));
    let bus: Vec<_> = lines.filter_map(|line| line.strip_prefix("bus ")).collect();
    if bus.is_empty() {
        return Err(format!("{service} isn't on the bus").into());
    }
    let all = bus.iter().flat_map(|line| line.split(", "));
    Ok(all.map(|line| format!("bus {line}\n")).collect())
}

/// The emoji for the emoji picker, and for names and messages with some. Its license is in
/// `share/fonts/noto/OFL.txt`.
const EMOJI: &str =
    "https://raw.githubusercontent.com/googlefonts/noto-emoji/v2.051/fonts/NotoColorEmoji.ttf";
const EMOJI_SHA256: &str = "72a635cb3d2f3524c51620cdde406b217204e8a6a06c6a096ff8ed4b5fd6e27b";

/// All keyboard layouts, and their names for System Settings. The other desktops only have those in
/// `user/xkbcommon/data`, which are from the same version.
const LAYOUTS: &str = "http://archive.ubuntu.com/ubuntu/pool/main/x/xkeyboard-config/xkeyboard-config_2.48.orig.tar.xz";
const LAYOUTS_SHA256: &str = "b77041324f0109f77161ee43743fe04baa485866af8460d31e476ad3f7648fd5";

/// The keys for KRunner. Those of other programs aren't here, because KWin can't start any: the
/// launcher waits for it. KRunner always runs.
const KEYS: &str = "share/kglobalaccel/org.kde.krunner.desktop";

/// What programs read from `/usr/share`. The rest is for building other programs.
const SHARED: &[&str] = &[
    "applications",
    "color-schemes",
    "config.kcfg",
    "desktop-directories",
    "dolphin",
    "icons",
    "kcmkeys",
    "kf6",
    "kio",
    "kwin",
    "knotifications6",
    // What there is to download, and where from.
    "knsrcfiles",
    "konsole",
    "plasma",
    "sddm",
    "solid",
    "systemsettings",
];

/// The library that the programs share. Only finished builds have one, if they aren't too old.
fn library(place: &Path) -> Result<Vec<Entry>> {
    let library = place.join(bundle::LIBRARY);
    if !library.exists() {
        return Ok(Vec::new());
    }
    let stripped = library.with_extension("stripped");
    qt::strip(&library, &stripped)?;
    Ok(vec![
        Entry {
            path: "lib".to_owned(),
            contents: None,
        },
        Entry {
            path: format!("lib/{}", bundle::NAME),
            contents: Some(fs::read(stripped)?),
        },
    ])
}

/// Builds the terminal for another desktop. Returns the program, what goes to `/usr`, and what
/// goes to `/etc`.
pub fn konsole() -> Result<(PathBuf, Vec<Entry>, Vec<Entry>)> {
    let place = prebuilt::get(&prebuilt::KDE, || Ok(build(Some(KONSOLE))?.place))?;
    let prefix = place.join("root/usr");
    let program = place.join(KONSOLE).with_extension("stripped");
    qt::strip(&prefix.join("bin").join(KONSOLE), &program)?;
    let mut usr = library(&place)?;
    for path in [
        "share/applications/org.kde.konsole.desktop",
        "share/knotifications6/konsole.notifyrc",
    ] {
        usr.push(Entry {
            path: path.to_owned(),
            contents: Some(fs::read(prefix.join(path))?),
        });
    }
    for directory in ["share/color-schemes", "share/konsole"] {
        let from = prefix.join(directory);
        if from.exists() {
            usr.push(Entry {
                path: directory.to_owned(),
                contents: None,
            });
            usr.extend(below(&format!("{directory}/"), entries(&from)?));
        }
    }
    usr.push(Entry {
        path: "share/knotifications6".to_owned(),
        contents: None,
    });
    usr.extend(icons_in(&fs::read(&program)?, &prefix)?);
    let ours = root().join("user/kde/files");
    let settings = |place: &str, path: &str| -> Result<Entry> {
        Ok(Entry {
            path: path.to_owned(),
            contents: Some(fs::read(ours.join(place).join(path))?),
        })
    };
    replace(
        &mut usr,
        vec![
            settings("usr", "share/needs/konsole.needs")?,
            settings("usr", "share/konsole/Minux.profile")?,
        ],
    );
    let etc = vec![settings("", "etc/xdg/konsolerc")?];
    Ok((program, usr, etc))
}

/// Builds what is missing.
pub fn parts() -> Result<Parts> {
    let ours = root().join("user/kde");
    let place = prebuilt::get(&prebuilt::KDE, || Ok(build(None)?.place))?;
    let tree = place.join("root");
    let prefix = tree.join("usr");
    let strip = |name: &'static str| -> Result<_> {
        let stripped = place.join(name).with_extension("stripped");
        qt::strip(&prefix.join("bin").join(name), &stripped)?;
        Ok((name, stripped))
    };
    let mut usr = Vec::new();
    usr.push(Entry {
        path: "share/kglobalaccel".to_owned(),
        contents: None,
    });
    usr.push(Entry {
        path: KEYS.to_owned(),
        contents: Some(fs::read(prefix.join(KEYS))?),
    });
    for &name in SHARED {
        let directory = prefix.join("share").join(name);
        if directory.exists() {
            usr.push(Entry {
                path: format!("share/{name}"),
                contents: None,
            });
            usr.extend(below(&format!("share/{name}/"), entries(&directory)?));
        }
    }
    usr.retain(|entry| !is_spare(&entry.path));
    // Without `NAME-symbolic`, KDE takes `NAME`, and most of these are the same picture.
    let icons: BTreeMap<_, _> = usr
        .iter()
        .filter(|entry| entry.path.starts_with("share/icons/"))
        .map(|entry| (entry.path.clone(), entry.contents.clone()))
        .collect();
    usr.retain(|entry| {
        let name = entry.path.strip_suffix("-symbolic.svg");
        name.is_none_or(|name| icons.get(&format!("{name}.svg")) != Some(&entry.contents))
    });
    let modules = entries(&prefix.join("lib/qml"))?;
    replace(&mut usr, library(&place)?);
    usr.extend(["lib/qml"].map(|path| Entry {
        path: path.to_owned(),
        contents: None,
    }));
    usr.extend(below("lib/qml/", modules).into_iter().filter(|entry| {
        let end = entry.path.rsplit(['.', '/']).next().unwrap_or_default();
        entry.contents.is_none() || !["a", "o", "qmltypes"].contains(&end)
    }));
    // For KDE, there is only a type of file if it finds one of these by its name. What it
    // knows about them is in Qt.
    usr.extend(mime_types(&place)?);
    let menus = entries(&tree.join("etc/xdg/menus"))?;
    let mut etc = below("etc/xdg/menus/", menus);
    etc.push(Entry {
        path: "etc/xdg/menus".to_owned(),
        contents: None,
    });
    // The programs of Minux itself have their buttons from here.
    let mut ours_too = entries(&root().join("user/lxqt/files/usr/share/applications"))?;
    // Plasma has its own button to log out.
    ours_too.retain(|entry| !entry.path.ends_with("leave.desktop"));
    replace(&mut usr, below("share/applications/", ours_too));
    // KWin knows the keyboard's layouts, and others leave that to it. The pointers, which it
    // draws, are in `files`.
    usr.push(Entry {
        path: "share/xkb".to_owned(),
        contents: None,
    });
    usr.extend(below(
        "share/xkb/",
        entries(&root().join("user/xkbcommon/data"))?,
    ));
    let layouts = crate::download(
        &root().join("target/xkeyboard-config-2.48"),
        LAYOUTS,
        LAYOUTS_SHA256,
    )?
    .join("xkeyboard-config-2.48");
    for directory in ["compat", "keycodes", "symbols", "types"] {
        let mut all = entries(&layouts.join(directory))?;
        all.retain(|entry| !entry.path.ends_with("meson.build"));
        replace(&mut usr, below(&format!("share/xkb/{directory}/"), all));
    }
    // Its own build only copies these.
    for (from, to) in [
        ("base.xml", "evdev.xml"),
        ("base.extras.xml", "evdev.extras.xml"),
    ] {
        usr.push(Entry {
            path: format!("share/xkb/rules/{to}"),
            contents: Some(fs::read(layouts.join("rules").join(from))?),
        });
    }
    // KDE's settings that differ from what its programs do without any.
    replace(&mut usr, entries(&ours.join("files/usr"))?);
    let emoji = crate::download(&root().join("target/noto-emoji-2.051"), EMOJI, EMOJI_SHA256)?;
    usr.push(Entry {
        path: "share/fonts/noto/NotoColorEmoji.ttf".to_owned(),
        contents: Some(fs::read(emoji.join("font.ttf"))?),
    });
    replace(&mut etc, below("etc/", entries(&ours.join("files/etc"))?));
    // Files that load with the kernel have short names.
    let (_, logout_prompt) = strip("ksmserver-logout-greeter")?;
    let (_, file_window) = strip("xdg-desktop-portal-kde")?;
    Ok(Parts {
        usr,
        etc,
        programs: vec![
            strip("kwin_wayland")?,
            strip("plasmashell")?,
            strip("krunner")?,
            strip("ksplashqml")?,
            strip("sddm-greeter")?,
            ("logout-prompt", logout_prompt),
            ("file-window", file_window),
        ],
        others: [
            "dolphin",
            KONSOLE,
            "knewstuff-dialog6",
            "plasma-emojier",
            "kmenuedit",
            "systemsettings",
        ]
        .into_iter()
        .map(strip)
        .collect::<Result<_>>()?,
    })
}

/// Qt's list of the types of files.
const MIME_TYPES: &str = "mime-types.xml";

/// Builds everything here, and says what of it images need.
pub fn contents() -> Result<prebuilt::Contents> {
    let place = build(None)?.place;
    let shared = SHARED.iter().map(|name| format!("root/usr/share/{name}"));
    let mut files: Vec<_> = shared.filter(|path| place.join(path).exists()).collect();
    files.push(format!("root/usr/{KEYS}"));
    files.extend(["root/usr/lib/qml", "root/etc/xdg/menus", MIME_TYPES].map(str::to_owned));
    let programs = PROGRAMS
        .iter()
        .map(|(name, package)| (format!("root/usr/bin/{name}"), place.join(package)))
        .collect();
    Ok(prebuilt::Contents {
        place,
        files,
        programs,
        path: vec![qt::programs()],
    })
}

/// Where everything is while it gets built.
struct Build {
    tools: Tools,
    sources: PathBuf,
    /// Has a directory for each package.
    place: PathBuf,
    /// Has what the packages installed.
    tree: PathBuf,
    /// For every package, with the paths.
    settings: Vec<String>,
    /// What [`source`] says about each package.
    keys: BTreeMap<&'static str, String>,
}

/// Builds and installs all packages of the desktop, or those up to `last`.
fn build(last: Option<&str>) -> Result<Build> {
    let end = PACKAGES
        .iter()
        .position(|package| Some(package.name) == last);
    let packages = &PACKAGES[..end.map_or(PACKAGES.len(), |end| end + 1)];
    let tools = qt::tools()?;
    let sources = root().join("target/kde");
    let glue = root().join("user/kde/glue");
    // Beside the Qt that it was built with.
    let place = tools.qt.with_file_name("kde");
    let tree = place.join("root");
    let patches = root().join("user/kde/patches");
    let mut keys = BTreeMap::new();
    // The tools for this computer have one of KWin's, so its sources are always needed.
    let kwin = PACKAGES[packages.len()..]
        .iter()
        .filter(|package| package.name == "kwin");
    for package in packages.iter().chain(kwin).chain(SOURCES) {
        keys.insert(package.name, source(&sources, &patches, package)?);
    }
    let all_keys: String = keys.values().map(String::as_str).collect();
    let settings = settings(&tools, &place, &tree, &glue);
    let mut build = Build {
        tools,
        sources,
        place,
        tree,
        settings,
        keys,
    };
    let descriptions = build.tree.join("usr/share/pkgconfig");
    describe_wayland(&build.tools, &descriptions)?;
    build.tools.packages = Some(descriptions);

    // Asking Ninja about every package takes minutes, even if there's nothing to do.
    let mut parts = [
        all_keys.clone(),
        build.settings.concat(),
        include_str!("kde/packages.rs").to_owned(),
    ]
    .concat()
    .into_bytes();
    for directory in ["glue", "patches", "tools"] {
        for entry in entries(&root().join("user/kde").join(directory))? {
            parts.extend(entry.path.into_bytes());
            parts.extend(entry.contents.unwrap_or_default());
        }
    }
    for entry in entries(&build.tools.sysroot)? {
        // The programs get linked again below if only a library changed.
        if entry.path.ends_with(".a") || entry.path == "lib/minux.ld" {
            continue;
        }
        // Ninja goes by these times too. A header can change without a new one.
        if entry.contents.is_some() {
            let changed = fs::metadata(build.tools.sysroot.join(&entry.path))?.modified()?;
            parts.extend(changed.duration_since(UNIX_EPOCH)?.as_nanos().to_le_bytes());
        }
        parts.extend(entry.path.into_bytes());
    }
    let state = hash_of(&parts);
    fs::create_dir_all(&build.place)?;
    fs::copy(
        qt::source(&root().join("target"))?
            .join("src/corelib/mimetypes/3rdparty/tika-mimetypes.xml"),
        build.place.join(MIME_TYPES),
    )?;
    let done = build.place.join(match last {
        None => "done".to_owned(),
        Some(last) => format!("done-{last}"),
    });
    let is_there = |name: &str| packages.iter().any(|package| package.name == name);
    let programs = || PROGRAMS.iter().filter(|(_, package)| is_there(package));
    for (name, package) in programs() {
        let program = build.place.join(package).join("bin").join(name);
        build.tools.forget_old(&program)?;
    }
    if fs::read_to_string(&done).is_ok_and(|old| old == state) {
        for (_, package) in programs() {
            build
                .tools
                .install(&build.place.join(package), &build.tree)?;
        }
        return Ok(build);
    }

    build.host_tools()?;
    let find = fs::read_to_string(glue.join("find.cmake"))?;
    for (number, package) in packages.iter().enumerate() {
        println!(
            "Building {} ({} of {})",
            package.name,
            number + 1,
            packages.len()
        );
        // Which pages there are depends on the others.
        let key = match package.name {
            "systemsettings" => [find.as_str(), &all_keys].concat(),
            _ => find.clone(),
        };
        build.package(package, &[], &key)?;
    }
    if last.is_none() {
        println!("Building Plasma's desktop");
    }
    // This one is in the middle, but its program has to have the parts from all of them.
    for package in packages
        .iter()
        .filter(|package| package.name == "plasma-workspace")
    {
        build.package(package, SHELL, &[find.as_str(), &all_keys].concat())?;
    }
    fs::write(done, state)?;
    Ok(build)
}

/// What CMake has to know for every package, without the `-D`. `place` has the programs for
/// this computer.
fn settings(tools: &Tools, place: &Path, tree: &Path, glue: &Path) -> Vec<String> {
    let mut settings: Vec<_> = SETTINGS.iter().map(|&setting| setting.to_owned()).collect();
    let prefixes = format!("{};{}", tree.join("usr").display(), glue.display());
    for name in [
        "CMAKE_PREFIX_PATH",
        "CMAKE_FIND_ROOT_PATH",
        "QT_ADDITIONAL_PACKAGES_PREFIX_PATH",
    ] {
        settings.push(format!("{name}={prefixes}"));
    }
    for (name, path) in [
        ("CMAKE_PROJECT_INCLUDE", glue.join("find.cmake")),
        ("KF6_HOST_TOOLING", place.join("host-kde")),
        ("MINUX_GLUE", glue.to_owned()),
        (
            "QT_ADDITIONAL_HOST_PACKAGES_PREFIX_PATH",
            place.join("host"),
        ),
        (
            "QtWaylandScanner_EXECUTABLE",
            tools.host.join("libexec/qtwaylandscanner"),
        ),
        (
            "QTWAYLANDSCANNER_KDE_EXECUTABLE",
            place.join("host-kde/bin/qtwaylandscanner_kde"),
        ),
    ] {
        settings.push(format!("{name}={}", path.display()));
    }
    settings
}

impl Build {
    /// Builds and installs a package. `key` is what else its settings depend on.
    fn package(&self, package: &Package, more: &[&str], key: &str) -> Result<()> {
        let own = [package.settings, more].concat();
        let own = own.into_iter().map(str::to_owned);
        let mut settings: Vec<_> = self.settings.iter().cloned().chain(own).collect();
        if package.name == "systemsettings" {
            // For `minux_page` in find.cmake.
            for (name, program) in [("OBJCOPY", "llvm-objcopy"), ("LINKER", "ld.lld")] {
                settings.push(format!("MINUX_{name}={}", tool(program).display()));
            }
        }
        let key = hash_of([&settings.concat(), key].concat().as_bytes());
        let build = self.place.join(package.name);
        self.start(&build, &[package.name])?;
        let configured = build.join(if more.is_empty() {
            "configured"
        } else {
            "configured-again"
        });
        if fs::read_to_string(&configured).is_ok_and(|old| old == key) {
            return self.tools.install(&build, &self.tree);
        }
        // Old settings would stay in there. And the first build is without what only the
        // second one has.
        for file in ["CMakeCache.txt", "configured", "configured-again"] {
            if file != "configured" || more.is_empty() {
                forget(&build.join(file))?;
            }
        }
        let settings: Vec<_> = settings
            .iter()
            .map(|setting| format!("-D{setting}"))
            .collect();
        let source = self.sources.join(package.name);
        self.tools.configure_program(&source, &build, &settings)?;
        self.tools.install(&build, &self.tree)?;
        fs::write(configured, key)?;
        Ok(())
    }

    /// Makes the directory for a build. Unpacked files have old times, so Ninja wouldn't see
    /// that a package is another one now.
    fn start(&self, build: &Path, packages: &[&str]) -> Result<()> {
        let keys = packages.iter().filter_map(|name| self.keys.get(name));
        let key: String = keys.map(String::as_str).collect();
        let sources = build.join("sources");
        if !fs::read_to_string(&sources).is_ok_and(|old| old == key) {
            if build.exists() {
                fs::remove_dir_all(build)?;
            }
            fs::create_dir_all(build)?;
            fs::write(sources, key)?;
        }
        Ok(())
    }

    /// Builds the programs that run on this computer while the packages are built.
    fn host_tools(&self) -> Result<()> {
        let installed = self.place.join("host");
        for (name, settings) in HOST_PACKAGES {
            let build = self.place.join(format!("host-{name}"));
            self.start(&build, &[name])?;
            let configured = build.join("configured");
            if !configured.exists() {
                println!("Building the tools of {name} for this computer");
                let prefix = format!("CMAKE_INSTALL_PREFIX={}", installed.display());
                let settings = [HOST_SETTINGS, settings, &[&prefix]].concat();
                self.tools
                    .configure_host(&self.sources.join(name), &build, &settings)?;
                fs::write(configured, "")?;
            }
            // The prefix is the whole path already.
            self.tools.install(&build, Path::new(""))?;
        }
        let build = self.place.join("host-kde");
        self.start(
            &build,
            &[
                "kf6-breeze-icons",
                "kf6-kcmutils",
                "kf6-kconfig",
                "kf6-sonnet",
                "kwin",
            ],
        )?;
        let sources = format!("KDE={}", self.sources.display());
        let settings = [HOST_SETTINGS, &[&sources]].concat();
        self.tools
            .configure_host(&root().join("user/kde/tools"), &build, &settings)?;
        self.tools.build(&build, &[])
    }
}

/// Tells packages where the descriptions of Wayland's protocols are, as Wayland's own
/// packages would.
fn describe_wayland(tools: &Tools, directory: &Path) -> Result<()> {
    fs::create_dir_all(directory)?;
    let protocols = root().join("user/lxqt/source/wayland-protocols");
    let wayland = root().join("user/libwayland/source/protocol");
    let scanner = tools.programs.join("wayland-scanner");
    for (name, version, text) in [
        (
            "wayland-protocols",
            "1.50",
            format!("pkgdatadir={}", protocols.display()),
        ),
        (
            "wayland-scanner",
            "1.25.0",
            format!(
                "pkgdatadir={}\nwayland_scanner={}",
                wayland.display(),
                scanner.display()
            ),
        ),
    ] {
        let text = format!("{text}\n\nName: {name}\nDescription: {name}\nVersion: {version}\n");
        fs::write(directory.join(format!("{name}.pc")), text)?;
    }
    Ok(())
}

/// Downloads a package and changes what its patch says, unless that's done. Returns what
/// tells this version of it from others. Another patch only gives the files that it
/// changes a new time.
fn source(sources: &Path, patches: &Path, package: &Package) -> Result<String> {
    let name = package.name;
    let patch = patches.join(name).with_extension("patch");
    let key = package.sha256.to_owned();
    let directory = sources.join(name);
    let done = sources.join(format!("{name}.done"));
    let applied = sources.join(format!("{name}.applied"));
    if fs::read_to_string(&done).is_ok_and(|old| old == key)
        && qt::update_patch(&applied, &patch, &directory)?
    {
        return Ok(key);
    }
    forget(&applied)?;
    println!("Downloading {name}");
    let new = sources.join("new");
    for old in [&directory, &new] {
        if old.exists() {
            fs::remove_dir_all(old)?;
        }
    }
    let address = match package.path.starts_with("https://") {
        true => package.path.to_owned(),
        false => format!("{SERVER}{}", package.path),
    };
    download(&new, &address, package.sha256)?;
    // Everything is in one directory, which has the version in its name.
    let inside = fs::read_dir(&new)?.filter_map(|entry| Some(entry.ok()?.path()));
    let inside = inside.into_iter().find(|path| path.is_dir());
    fs::rename(inside.ok_or("a package has no directory")?, &directory)?;
    fs::remove_dir_all(&new)?;
    for name in LEFT_OUT {
        let path = directory.join(name);
        if path.exists() {
            fs::remove_dir_all(path)?;
        }
    }
    if patch.exists() {
        qt::apply(&patch, &directory)?;
        fs::copy(&patch, &applied)?;
    } else {
        fs::write(&applied, "")?;
    }
    fs::write(done, &key)?;
    Ok(key)
}

fn hash_of(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn forget(file: &Path) -> Result<()> {
    if file.exists() {
        fs::remove_file(file)?;
    }
    Ok(())
}

/// An empty file for each type of file that Qt knows, in a directory for each kind.
fn mime_types(place: &Path) -> Result<Vec<Entry>> {
    let list = fs::read_to_string(place.join(MIME_TYPES))?;
    let types = list.split("<mime-type type=\"").skip(1);
    let types: BTreeSet<_> = types
        .filter_map(|rest| rest.split('"').next())
        .filter(|name| !name.contains([';', ' ']) && name.split('/').count() == 2)
        .collect();
    let kinds: BTreeSet<_> = types
        .iter()
        .filter_map(|name| name.split('/').next())
        .collect();
    let directories = kinds.iter().map(|kind| format!("share/mime/{kind}"));
    let directories = ["share/mime".to_owned()].into_iter().chain(directories);
    let files = types.iter().map(|name| Entry {
        path: format!("share/mime/{name}.xml"),
        contents: Some(Vec::new()),
    });
    Ok(directories
        .map(|path| Entry {
            path,
            contents: None,
        })
        .chain(files)
        .collect())
}

/// The icons that a program has the names of. Another desktop has a few of the same set, and
/// lists the sizes that it has.
fn icons_in(program: &[u8], prefix: &Path) -> Result<Vec<Entry>> {
    let is_part = |byte: &u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-');
    let mut names: BTreeSet<Vec<u8>> = program
        .split(|byte| !is_part(byte))
        .map(<[u8]>::to_vec)
        .collect();
    // Qt's own strings have two bytes for each letter.
    for start in 0..2 {
        let mut name = Vec::new();
        for pair in program[start..].as_chunks::<2>().0 {
            if pair[1] == 0 && is_part(&pair[0]) {
                name.push(pair[0]);
            } else {
                names.insert(std::mem::take(&mut name));
            }
        }
    }
    let mut found = Vec::new();
    for directory in ["actions/16", "actions/22", "preferences/22", "status/22"] {
        let place = format!("share/icons/breeze/{directory}");
        for entry in entries(&prefix.join(&place))? {
            let name = entry.path.strip_suffix(".svg").unwrap_or_default();
            if entry.contents.is_some() && names.contains(name.as_bytes()) {
                found.push(Entry {
                    path: format!("{place}/{}", entry.path),
                    contents: entry.contents,
                });
            }
        }
    }
    Ok(found)
}

/// Whether this is an icon that nothing here needs. The file service has a limit, and
/// there are 28000.
fn is_spare(path: &str) -> bool {
    let Some(path) = path.strip_prefix("share/icons/") else {
        return false;
    };
    // The dark theme has the same pictures, which get their colors when they're drawn, and it takes
    // what it doesn't have from the light one. The others are for screens with more pixels per
    // inch, or for sizes that are drawn from the next one.
    const SPARE: &[&str] = &[
        "breeze/actions/12",
        "breeze/actions/48",
        "breeze/actions/64",
        "breeze/places/96",
        "breeze/status/64",
    ];
    // KDE wants one directory with icons there, even if it's empty.
    const DARK: &[&str] = &[
        "breeze-dark",
        "breeze-dark/index.theme",
        "breeze-dark/actions",
        "breeze-dark/actions/22",
    ];
    let is_below = |start: &&str| {
        path.strip_prefix(*start)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    };
    let is_dark = path.starts_with("breeze-dark") && !DARK.contains(&path);
    is_dark || path.contains("@2x") || path.contains("@3x") || SPARE.iter().any(is_below)
}
