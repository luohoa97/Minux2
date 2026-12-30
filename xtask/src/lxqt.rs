//! Builds LXQt for Minux, with the Qt from [`qt`].
//!
//! Each package gets installed into a directory that looks like the root of a system, where
//! the next one finds it. An image gets what its programs read from there.

use crate::{
    Distro, Entry, Result, add_missing, built, entries, gtk, kde, prebuilt, programs, qt, root,
    sysroot,
};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// What to build, in this order, with the settings of each.
const PACKAGES: &[(&str, &[&str])] = &[
    (
        "kf6-extra-cmake-modules",
        &["-DBUILD_DOC=OFF", "-DBUILD_TESTING=OFF"],
    ),
    ("lxqt-build-tools", &[]),
    ("lxqt-menu-data", &[]),
    ("qt6-svg", &[]),
    (
        "kf6-kwindowsystem",
        &[
            "-DBUILD_TESTING=OFF",
            "-DKF_IGNORE_PLATFORM_CHECK=ON",
            "-DKWINDOWSYSTEM_QML=OFF",
            "-DKWINDOWSYSTEM_WAYLAND=OFF",
            "-DKWINDOWSYSTEM_X11=OFF",
        ],
    ),
    ("layer-shell-qt", &["-DBUILD_TESTING=OFF"]),
    ("libqtxdg", &[]),
    ("lxqt-qtplugin", &[]),
    (
        "liblxqt",
        &[
            "-DBUILD_BACKLIGHT_LINUX_BACKEND=OFF",
            "-DMINUX_FIND=GuiPrivate",
        ],
    ),
    ("lxqt-globalkeys", &["-DMINUX_FIND=GuiPrivate"]),
    ("lxqt-themes", &[]),
    (
        "lxqt-panel",
        &[
            "-DMINUX_FIND=GuiPrivate;WaylandClientPrivate;Concurrent;Svg",
            "-DBACKLIGHT_PLUGIN=No",
            "-DCOLORPICKER_PLUGIN=No",
            "-DCPULOAD_PLUGIN=No",
            "-DCUSTOMCOMMAND_PLUGIN=No",
            "-DDIRECTORYMENU_PLUGIN=No",
            "-DDOM_PLUGIN=No",
            "-DKBINDICATOR_PLUGIN=No",
            "-DMOUNT_PLUGIN=No",
            "-DNETWORKMONITOR_PLUGIN=No",
            "-DQEYES_PLUGIN=No",
            "-DSENSORS_PLUGIN=No",
            "-DSTATUSNOTIFIER_PLUGIN=No",
            "-DSYSSTAT_PLUGIN=No",
            "-DTRAY_PLUGIN=No",
            "-DVOLUME_PLUGIN=No",
        ],
    ),
    (
        "lxqt-config",
        &[
            "-DMINUX_FIND=GuiPrivate;Svg",
            "-DWITH_BRIGHTNESS=OFF",
            "-DWITH_INPUT=OFF",
            "-DWITH_LOCALE=OFF",
            "-DWITH_MONITOR=OFF",
        ],
    ),
    (
        "lxqt-notificationd",
        &["-DMINUX_FIND=GuiPrivate;WaylandClientPrivate;Svg"],
    ),
    ("libexif", &[]),
    ("libfm-qt", &["-DMINUX_FIND=GuiPrivate"]),
    (
        "pcmanfm-qt",
        &[
            "-DMINUX_FIND=GuiPrivate;WaylandClientPrivate;Svg",
            "-DMINUX_STATIC=gio-unix-2.0;gthread-2.0",
        ],
    ),
    (
        "muparser",
        &[
            "-DENABLE_SAMPLES=OFF",
            "-DENABLE_OPENMP=OFF",
            "-DBUILD_TESTING=OFF",
            "-DCMAKE_POLICY_VERSION_MINIMUM=3.5",
        ],
    ),
    (
        "lxqt-runner",
        &[
            "-DMINUX_FIND=GuiPrivate;WaylandClientPrivate;Svg",
            "-DRUNNER_VBOX=OFF",
        ],
    ),
];

/// Those that use GLib.
const WITH_GLIB: &[&str] = &["libfm-qt", "pcmanfm-qt"];

/// The programs, each with its package and where that builds it. They get LXQt's plugin for
/// Qt.
const PROGRAMS: &[(&str, &str, &str)] = &[
    ("lxqt-panel", "lxqt-panel", "panel"),
    ("lxqt-notificationd", "lxqt-notificationd", "src"),
    ("lxqt-config", "lxqt-config", "src"),
    (
        "lxqt-config-appearance",
        "lxqt-config",
        "lxqt-config-appearance",
    ),
    (
        "lxqt-config-file-associations",
        "lxqt-config",
        "lxqt-config-file-associations",
    ),
    ("lxqt-config-notificationd", "lxqt-notificationd", "config"),
    ("pcmanfm-qt", "pcmanfm-qt", "pcmanfm"),
    ("lxqt-runner", "lxqt-runner", ""),
];

/// Those that init starts, because they may place themselves on the screen. The launcher
/// starts the others.
const FROM_INIT: &[&str] = &["lxqt-panel", "lxqt-notificationd", "pcmanfm-qt"];

/// What init starts, in place of its own list.
pub const SERVICES: &str = include_str!("../services/lxqt");

/// What programs read from `/usr/share`. The rest is for building other programs.
const SHARED: &[&str] = &[
    "applications",
    "desktop-directories",
    "icons",
    "libfm-qt6",
    "lxqt",
    "pcmanfm-qt",
];

/// Everything that a desktop adds to an image.
pub struct Parts {
    pub usr: Vec<Entry>,
    pub etc: Vec<Entry>,
    /// The programs that init starts, with their files.
    pub programs: Vec<(&'static str, PathBuf)>,
    /// Those that the launcher starts.
    pub others: Vec<(&'static str, PathBuf)>,
}

impl Parts {
    pub fn add_to_usr(&self, usr: &mut Vec<Entry>) -> Result<()> {
        add_missing(usr, &self.usr);
        // The panel looks for its own path there, to find the theme for its name.
        for (name, program) in self.programs.iter().chain(&self.others) {
            usr.push(Entry {
                path: format!("bin/{name}"),
                contents: Some(fs::read(program)?),
            });
        }
        // For the terminal.
        for (path, file) in [
            ("bin/fish", built("fish")),
            (
                "share/needs/fish.needs",
                root().join("user/fish/fish.needs"),
            ),
        ] {
            usr.push(Entry {
                path: path.to_owned(),
                contents: Some(fs::read(file)?),
            });
        }
        Ok(())
    }

    pub fn add_to_system(&self, system: &mut Distro) -> Result<()> {
        // Labwc's own keys and menu start the terminal of the desktop. Without one, that's
        // Weston's.
        for entry in &mut system.rest {
            if entry.path.starts_with("etc/xdg/labwc/")
                && let Some(Ok(text)) = entry.contents.as_deref().map(str::from_utf8)
            {
                let text = text.replace("/usr/bin/weston-terminal", "/usr/bin/konsole");
                entry.contents = Some(text.into());
            }
        }
        add_missing(&mut system.rest, &self.etc);
        // Init only has what the bootloader loaded.
        for (name, program) in &self.programs {
            let name = if *name == "lxqt-notificationd" {
                "notificationd"
            } else {
                name
            };
            system.boot.push((name.to_owned(), fs::read(program)?));
        }
        Ok(())
    }
}

/// Where the everyday programs are, each in a directory of its own. Those of
/// [`programs::hatpak`] are there too.
const EVERYDAY: &str = "everyday";

/// The packages, built.
struct Built {
    tools: qt::Tools,
    /// Where they were built.
    place: PathBuf,
    /// Where they are installed, which looks like the root of a system.
    tree: PathBuf,
}

/// What goes into the `.hatpak` of one of [`programs::HATPAKS`].
pub fn hatpak(name: &str) -> Result<Vec<Entry>> {
    let place = prebuilt::get(&prebuilt::LXQT, finish)?;
    programs::hatpak(&place.join(EVERYDAY), name)
}

/// Builds what is missing of the desktop itself.
fn build() -> Result<Built> {
    let tools = qt::tools()?;
    let ours = root().join("user/lxqt");
    let source = source(&ours)?;
    // Beside the Qt that it's built with.
    let place = tools.qt.with_file_name("lxqt").join("desktop");
    let tree = place.join("root");
    let prefix = tree.join("usr");
    // The second one has a stand-in for a package that we don't build.
    let packages = format!("{};{}", prefix.display(), ours.join("glue").display());
    let glib = gtk::glib()?.join("usr");
    for (package, settings) in PACKAGES {
        let build = place.join(package);
        let mut packages = packages.clone();
        if WITH_GLIB.contains(package) {
            packages = format!("{packages};{}", glib.display());
        }
        let mut all = vec![
            "-DBUILD_SHARED_LIBS=OFF".to_owned(),
            "-DCMAKE_INSTALL_PREFIX=/usr".to_owned(),
            format!("-DCMAKE_PREFIX_PATH={packages}"),
            format!("-DCMAKE_FIND_ROOT_PATH={packages}"),
            format!("-DQT_ADDITIONAL_PACKAGES_PREFIX_PATH={packages}"),
            format!("-DMINUX_GLUE={}", ours.join("glue").display()),
            format!(
                "-DCMAKE_PROJECT_INCLUDE={}",
                ours.join("glue/find.cmake").display()
            ),
            format!(
                "-DWaylandProtocols_DATADIR={}",
                source.join("wayland-protocols").display()
            ),
        ];
        if PROGRAMS.iter().any(|(_, from, _)| from == package) {
            let plugin = prefix.join("lib/libqtlxqt.a");
            all.push(format!("-DMINUX_THEME={}", plugin.display()));
        }
        all.extend(settings.iter().map(|&setting| setting.to_owned()));
        let configured = build.join("configured");
        let settings = all.concat();
        if !fs::read_to_string(&configured).is_ok_and(|old| old == settings) {
            println!("Building {package}");
            // Old settings would stay in there.
            if build.exists() {
                fs::remove_dir_all(&build)?;
            }
            tools.configure_program(&source.join(package), &build, &all)?;
            fs::write(configured, settings)?;
        }
        for (name, from, directory) in PROGRAMS {
            if from == package {
                tools.forget_old(&build.join(directory).join(name))?;
            }
        }
        tools.install(&build, &tree)?;
        if *package == "muparser" {
            // It names the directory where a system has its headers, so the runner would get
            // those of this computer.
            let file = prefix.join("lib/pkgconfig/muparser.pc");
            let text = fs::read_to_string(&file)?;
            fs::write(
                file,
                text.replace("prefix=/usr\n", "prefix=${pcfiledir}/../..\n"),
            )?;
        }
    }
    Ok(Built { tools, place, tree })
}

/// Builds everything that is missing, and returns the directory with what images need.
fn finish() -> Result<PathBuf> {
    let Built { tools, place, tree } = build()?;
    // Something to do on it.
    let everyday = programs::build(&tools, &tree, &root().join("user/lxqt/glue"))?;
    for (name, installed) in everyday {
        let to = place.join(EVERYDAY).join(name);
        if to.exists() {
            fs::remove_dir_all(&to)?;
        }
        sysroot::copy(&installed.join("share"), &to.join("share"))?;
        fs::create_dir_all(to.join("bin"))?;
        fs::copy(installed.join("bin").join(name), to.join("bin").join(name))?;
    }
    Ok(place)
}

/// Builds everything here, and says what of it images need.
pub fn contents() -> Result<prebuilt::Contents> {
    let place = finish()?;
    let mut files: Vec<_> = ["root/etc", EVERYDAY].map(str::to_owned).into();
    files.extend(SHARED.iter().map(|name| format!("root/usr/share/{name}")));
    let mut programs: Vec<_> = PROGRAMS
        .iter()
        .map(|(name, package, _)| (format!("root/usr/bin/{name}"), place.join(package)))
        .collect();
    let tools = qt::tools()?;
    let glue = root().join("user/lxqt/glue");
    for (name, installed) in programs::build(&tools, &place.join("root"), &glue)? {
        // It's in `root/usr` of the directory that it was built in.
        let build = installed.ancestors().nth(2).ok_or("a strange path")?;
        programs.push((format!("{EVERYDAY}/{name}/bin/{name}"), build.to_owned()));
    }
    Ok(prebuilt::Contents {
        place,
        files,
        programs,
        path: vec![tools.programs],
    })
}

/// Everything that LXQt adds to an image.
pub fn parts() -> Result<Parts> {
    let ours = root().join("user/lxqt");
    let place = prebuilt::get(&prebuilt::LXQT, finish)?;
    let tree = place.join("root");
    let prefix = tree.join("usr");
    let mut programs = Vec::new();
    let mut others = Vec::new();
    for &(name, _, _) in PROGRAMS {
        let stripped = place.join(name).with_extension("stripped");
        qt::strip(&prefix.join("bin").join(name), &stripped)?;
        let is_from_init = FROM_INIT.contains(&name);
        let list = if is_from_init {
            &mut programs
        } else {
            &mut others
        };
        list.push((name, stripped));
    }
    let mut usr = below("share/", entries(&prefix.join("share"))?);
    usr.retain(|entry| {
        let directory = entry.path.split('/').nth(1).unwrap_or_default();
        // It would need an argument, which the launcher can't give yet. A right click on the
        // desktop opens the same page.
        SHARED.contains(&directory) && !entry.path.ends_with("/pcmanfm-qt-desktop-pref.desktop")
    });
    let mut etc = below("etc/", entries(&tree.join("etc"))?);
    // Our own settings come before those of LXQt.
    replace(&mut usr, entries(&ours.join("files/usr"))?);
    replace(&mut etc, below("etc/", entries(&ours.join("files/etc"))?));
    // Something to do on it.
    let everyday = programs::parts(&place.join(EVERYDAY))?;
    add_missing(&mut usr, &everyday);
    let (konsole, files, settings) = kde::konsole()?;
    others.push(("konsole", konsole));
    add_missing(&mut usr, &files);
    add_missing(&mut etc, &settings);
    let list = opened_by(&usr);
    replace(&mut usr, vec![list]);
    Ok(Parts {
        usr,
        etc,
        programs,
        others,
    })
}

/// The programs for each type of file, which is what `update-desktop-database` makes.
fn opened_by(usr: &[Entry]) -> Entry {
    let mut programs = BTreeMap::<&str, Vec<&str>>::new();
    for entry in usr {
        let name = entry.path.strip_prefix("share/applications/");
        let name = name.filter(|name| name.ends_with(".desktop"));
        let text = entry.contents.as_deref().map(str::from_utf8);
        let (Some(name), Some(Ok(text))) = (name, text) else {
            continue;
        };
        let types = text.lines().find_map(|line| line.strip_prefix("MimeType="));
        for kind in types.unwrap_or_default().split(';') {
            if !kind.trim().is_empty() {
                programs.entry(kind.trim()).or_default().push(name);
            }
        }
    }
    let mut text = String::from("[MIME Cache]\n");
    for (kind, names) in programs {
        text += &format!("{kind}={};\n", names.join(";"));
    }
    Entry {
        path: "share/applications/mimeinfo.cache".into(),
        contents: Some(text.into()),
    }
}

pub fn below(directory: &str, mut entries: Vec<Entry>) -> Vec<Entry> {
    for entry in &mut entries {
        entry.path.insert_str(0, directory);
    }
    entries
}

pub fn replace(all: &mut Vec<Entry>, new: Vec<Entry>) {
    all.retain(|old| new.iter().all(|new| new.path != old.path));
    all.extend(new);
    // Directories before what's in them.
    all.sort_by(|a, b| a.path.cmp(&b.path));
}

/// Copies the sources and makes the changes of `minux.patch` in the copy. Its name says
/// what is in it.
fn source(ours: &Path) -> Result<PathBuf> {
    let patch = ours.join("minux.patch");
    let mut files = entries(&ours.join("source"))?;
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hash = Sha256::new();
    hash.update(fs::read(&patch)?);
    for file in &files {
        hash.update(&file.path);
        hash.update(file.contents.as_deref().unwrap_or_default());
    }
    let hash = format!("{:x}", hash.finalize());
    let source = root().join("target/lxqt/source");
    let done = source.with_extension("done");
    if fs::read_to_string(&done).is_ok_and(|old| old == hash) {
        return Ok(source);
    }
    let new = source.with_extension("new");
    if new.exists() {
        fs::remove_dir_all(&new)?;
    }
    fs::create_dir_all(&new)?;
    for file in &files {
        let path = new.join(&file.path);
        match &file.contents {
            Some(contents) => fs::write(path, contents)?,
            None => fs::create_dir_all(path)?,
        }
    }
    qt::apply(&patch, &new)?;
    // Only what changed gets a new time, so that Ninja compiles only what needs it.
    qt::update(&new, &source)?;
    fs::remove_dir_all(new)?;
    fs::write(done, hash)?;
    Ok(source)
}
