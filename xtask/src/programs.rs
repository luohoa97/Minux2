//! Builds everyday programs with the Qt from [`qt`]: real ones that others wrote, as `.hatpak`
//! files, and for the image of LXQt our window that installs them.
//!
//! All of them take the same steps. Whatever is different about one is in its line of the
//! tables here, and in `user/programs/NAME`: what we change in `minux.patch`, and what it
//! may use in `NAME.needs`.

use crate::{Entry, Result, add_missing, download, entries, qt, root};
use hatpak_core::{About, NEEDS};
use sha2::{Digest, Sha256};
use start_page::Needs;
use std::{
    fs,
    path::{Path, PathBuf},
};

struct Package {
    name: &'static str,
    /// Where its release is. All of them have the same file. Ours has none, because its source
    /// is in `user/programs/NAME`.
    sources: &'static [&'static str],
    sha256: &'static str,
    /// The directory in the archive that has its `CMakeLists.txt`.
    directory: &'static str,
    settings: &'static [&'static str],
}

impl Package {
    /// Where the program will find its own files. That's another place for a `.hatpak`.
    fn prefix(&self) -> &'static str {
        match HATPAKS.iter().any(|package| package.name == self.name) {
            true => hatpak_core::APP,
            false => "/usr",
        }
    }
}

/// What those in [`HATPAKS`] use and nobody else does, in this order.
const LIBRARIES: &[Package] = &[
    // Finds words that aren't spelled right, for FeatherPad.
    Package {
        name: "hunspell",
        sources: &["https://github.com/hunspell/hunspell/archive/refs/tags/v1.7.6.tar.gz"],
        sha256: "4fa9c52a5337fb0a3e03f3212b6372d0159eac3d1a3e6e938e8897ff3d9c3d0c",
        directory: "hunspell-1.7.6",
        settings: &[],
    },
    // Reads and draws PDFs, for qpdfview. Its own site isn't reachable from everywhere.
    Package {
        name: "poppler",
        sources: &[
            "http://archive.ubuntu.com/ubuntu/pool/main/p/poppler/poppler_26.11.0.orig.tar.xz",
            "https://poppler.freedesktop.org/poppler-26.11.0.tar.xz",
        ],
        sha256: "41c32680160addf5a8dd7a830e4869c01e9f6bee1abb91e44fabd1ba9d7828fb",
        directory: "poppler-26.11.0",
        settings: &[
            "-DBUILD_MANUAL_TESTS=OFF",
            "-DENABLE_BOOST=OFF",
            "-DENABLE_BROTLI=OFF",
            "-DENABLE_CPP=OFF",
            "-DENABLE_GLIB=OFF",
            "-DENABLE_GPGME=OFF",
            "-DENABLE_HARFBUZZ=OFF",
            "-DENABLE_LCMS=OFF",
            "-DENABLE_LIBCURL=OFF",
            "-DENABLE_LIBOPENJPEG=OFF",
            "-DENABLE_LIBTIFF=OFF",
            "-DENABLE_NSS3=OFF",
            "-DENABLE_QT5=OFF",
            "-DENABLE_UTILS=OFF",
            "-DBUILD_QT6_TESTS=OFF",
            "-DBUILD_QT5_TESTS=OFF",
        ],
    },
];

/// What comes with the desktop. Each has the name of its command.
const PROGRAMS: &[Package] = &[Package {
    name: "install-hatpak",
    sources: &[],
    sha256: "",
    directory: "",
    settings: &["-DMINUX_FIND=GuiPrivate;Svg"],
}];

/// The everyday programs. They aren't in any image, so that people have them on every desktop
/// and keep them when they go to another one. Whoever wants one installs its `.hatpak`, and
/// `user/programs/NAME/about` is what that says about itself.
const HATPAKS: &[Package] = &[
    Package {
        name: "featherpad",
        sources: &["https://github.com/tsujan/FeatherPad/archive/refs/tags/V1.6.4.tar.gz"],
        sha256: "1442f14aefdb0de26822562d69c446b0e2b4e607597925a2e0c2c7b063e1654e",
        directory: "FeatherPad-1.6.4",
        settings: &["-DMINUX_FIND=GuiPrivate;Svg", "-DWITHOUT_X11=ON"],
    },
    Package {
        name: "gottet",
        sources: &["https://github.com/gottcode/gottet/archive/refs/tags/v1.2.8.tar.gz"],
        sha256: "8ecdb6d960fcad07d336178bcc493df0028bf94e0258860dc9709eecf243d085",
        directory: "gottet-1.2.8",
        settings: &["-DMINUX_FIND=GuiPrivate;Svg"],
    },
    Package {
        name: "qpdfview",
        sources: &[
            "http://archive.ubuntu.com/ubuntu/pool/universe/q/qpdfview/qpdfview_0.5.0+ds.orig.tar.xz",
            "https://launchpad.net/ubuntu/+archive/primary/+sourcefiles/qpdfview/0.5.0+ds-7/qpdfview_0.5.0+ds.orig.tar.xz",
        ],
        sha256: "734e9648b427e864508efb375ca79b586011ed7dd2b8d340fe1d334ca0f02808",
        directory: "qpdfview-0.5",
        settings: &["-DMINUX_FIND=GuiPrivate;Svg", "-DPOPPLER_VERSION=26.11.0"],
    },
    Package {
        name: "qview",
        sources: &["https://github.com/jurplel/qView/archive/refs/tags/7.1.tar.gz"],
        sha256: "89189b508b60526af09a15bc7b467eecb7f3d074f5dd21d251afe23406b24e8a",
        directory: "qView-7.1",
        settings: &["-DMINUX_FIND=GuiPrivate;Svg"],
    },
    Package {
        name: "simsu",
        sources: &["https://github.com/gottcode/simsu/archive/refs/tags/v1.4.8.tar.gz"],
        sha256: "6cee464483afd25fdb4dbb6b9e348b04e653f469e81d29ff39b7dae10ce49f72",
        directory: "simsu-1.4.8",
        settings: &["-DMINUX_FIND=GuiPrivate;Svg"],
    },
    Package {
        name: "speedcrunch",
        sources: &["https://github.com/heldercorreia/speedcrunch/archive/refs/tags/v1.2.0.tar.gz"],
        sha256: "7c0c2d47779c5a6b485bcf09ed2a3f1698b0d1dcfc9f8c3953459df3de44635d",
        directory: "speedcrunch-1.2.0/src",
        settings: &["-DMINUX_FIND=GuiPrivate;Svg"],
    },
];

/// The name and the version of each program in [`HATPAKS`].
pub fn hatpaks() -> impl Iterator<Item = Result<(&'static str, String)>> {
    HATPAKS.iter().map(|package| {
        let about = fs::read_to_string(ours(package.name).join("about"))?;
        let about = About::parse(&about).map_err(|why| format!("{}: {why}", package.name))?;
        Ok((package.name, about.version.to_owned()))
    })
}

/// The files for the `.hatpak` of the program `name` of [`HATPAKS`]. `place` is the same as
/// for [`parts`].
pub fn hatpak(place: &Path, name: &str) -> Result<Vec<Entry>> {
    if !HATPAKS.iter().any(|package| package.name == name) {
        return Err("there is no such program".into());
    }
    let installed = place.join(name);
    let stripped = place.join(name).with_extension("stripped");
    qt::strip(&installed.join("bin").join(name), &stripped)?;
    // What it's called there differs, but there is only one.
    let menu = entries(&installed.join("share/applications"))?;
    let menu = menu.iter().find(|entry| entry.path.ends_with(".desktop"));
    let menu = &menu.ok_or("it has no entry for the menu")?.path;
    let files = [
        ("about".to_owned(), ours(name).join("about")),
        (format!("bin/{name}"), stripped),
        (
            format!("{NEEDS}/{name}.needs"),
            ours(name).join(format!("{name}.needs")),
        ),
        (
            format!("share/applications/{name}.desktop"),
            installed.join("share/applications").join(menu),
        ),
        (format!("share/icons/{name}.png"), icon(&installed, name)?),
    ];
    let mut all = Vec::new();
    for (path, file) in files {
        let contents = fs::read(&file).map_err(|why| format!("{}: {why}", file.display()))?;
        let contents = Some(contents);
        all.push(Entry { path, contents });
    }
    // Its help, for example. It finds that in `/app`, see [`Package::prefix`].
    let own = installed.join("share").join(name);
    if own.exists() {
        for mut entry in entries(&own)? {
            entry.path.insert_str(0, &format!("share/{name}/"));
            all.push(entry);
        }
    }
    Ok(all)
}

/// The program's icon as a PNG picture. Some only have it as SVG, and then we have one.
fn icon(installed: &Path, name: &str) -> Result<PathBuf> {
    let own = ours(name).join("icon.png");
    if own.exists() {
        return Ok(own);
    }
    let icons = installed.join("share/icons/hicolor/128x128/apps");
    let all = entries(&icons).map_err(|why| format!("{}: {why}", icons.display()))?;
    let icon = all.iter().find(|entry| entry.path.ends_with(".png"));
    Ok(icons.join(&icon.ok_or("it has no icon")?.path))
}

/// The look from LXQt's settings, and what that uses.
fn theme(system: &Path) -> String {
    ["libqtlxqt.a", "libQt6XdgIconLoader.a", "libQt6Svg.a"]
        .map(|name| system.join("usr/lib").join(name).display().to_string())
        .join(" ")
}

/// Builds what is missing. `system` is where the libraries of the desktop are installed,
/// and `glue` has what CMake needs to know about Minux. Returns where each program is
/// installed.
pub fn build(
    tools: &qt::Tools,
    system: &Path,
    glue: &Path,
) -> Result<Vec<(&'static str, PathBuf)>> {
    // Beside the Qt that they're built with.
    let place = tools.qt.with_file_name("programs");
    let mut found = vec![system.join("usr"), glue.to_owned()];
    for library in LIBRARIES {
        let tree = install(tools, library, &place, &found, glue, None)?;
        found.push(tree.join("usr"));
    }
    let theme = theme(system);
    PROGRAMS
        .iter()
        .chain(HATPAKS)
        .map(|program| {
            let tree = install(tools, program, &place, &found, glue, Some(&theme))?;
            Ok((
                program.name,
                tree.join(program.prefix().trim_start_matches('/')),
            ))
        })
        .collect()
}

/// The files for `/usr` of what [`build`] made. In `place`, each program has a directory
/// with its name.
pub fn parts(place: &Path) -> Result<Vec<Entry>> {
    let mut usr = Vec::new();
    for program in PROGRAMS {
        let name = program.name;
        let installed = place.join(name);

        // The rest of `share` is for other systems.
        let mut shared = entries(&installed.join("share"))?;
        shared.retain(|entry| {
            let directory = entry.path.split('/').next();
            ["applications", "icons", name]
                .map(Some)
                .contains(&directory)
        });
        for entry in &mut shared {
            entry.path.insert_str(0, "share/");
        }
        add_missing(&mut usr, &shared);

        let stripped = place.join(name).with_extension("stripped");
        qt::strip(&installed.join("bin").join(name), &stripped)?;
        let needs = fs::read_to_string(ours(name).join(format!("{name}.needs")))?;
        Needs::parse(&needs).map_err(|line| format!("{name}.needs: line {line} makes no sense"))?;
        for (path, contents) in [
            (format!("bin/{name}"), fs::read(stripped)?),
            (format!("share/needs/{name}.needs"), needs.into()),
        ] {
            let contents = Some(contents);
            usr.push(Entry { path, contents });
        }
    }
    Ok(usr)
}

fn ours(name: &str) -> PathBuf {
    root().join("user/programs").join(name)
}

/// Builds a package and installs it into a directory of its own, which looks like the root
/// of a system.
fn install(
    tools: &qt::Tools,
    package: &Package,
    place: &Path,
    found: &[PathBuf],
    glue: &Path,
    theme: Option<&str>,
) -> Result<PathBuf> {
    let source = source(package)?;
    let found: Vec<_> = found
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    let found = found.join(";");
    let mut settings = vec![
        "-DBUILD_SHARED_LIBS=OFF".to_owned(),
        "-DBUILD_TESTING=OFF".to_owned(),
        format!("-DCMAKE_INSTALL_PREFIX={}", package.prefix()),
        format!("-DCMAKE_PREFIX_PATH={found}"),
        format!("-DCMAKE_FIND_ROOT_PATH={found}"),
        format!("-DQT_ADDITIONAL_PACKAGES_PREFIX_PATH={found}"),
        format!("-DMINUX_GLUE={}", glue.display()),
        format!(
            "-DCMAKE_PROJECT_INCLUDE={}",
            glue.join("find.cmake").display()
        ),
    ];
    settings.extend(theme.map(|theme| format!("-DMINUX_THEME={theme}")));
    settings.extend(package.settings.iter().map(|&setting| setting.to_owned()));

    // Settings of an older build could stay in CMake's cache.
    let hash = hash([
        settings.concat().as_bytes(),
        source.to_string_lossy().as_bytes(),
    ]);
    let build = place.join(format!("{}-{hash}", package.name));
    if !build.join("configured").exists() {
        println!("Building {}", package.name);
        tools.configure_program(&source, &build, &settings)?;
        fs::write(build.join("configured"), "")?;
    }
    let tree = build.join("root");
    // The one that Ninja links, not the copy in the tree, which it would only copy again.
    if let Some(program) = find(&build, package.name)? {
        tools.forget_old(&program)?;
    }
    tools.install(&build, &tree)?;
    Ok(tree)
}

/// Finds the program that Ninja linked in `build`. Each package has it somewhere else.
fn find(build: &Path, name: &str) -> Result<Option<PathBuf>> {
    for entry in fs::read_dir(build)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            if entry.file_name() == "root" {
                continue;
            }
            if let Some(found) = find(&path, name)? {
                return Ok(Some(found));
            }
        } else if entry.file_name() == name {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Downloads a release once, and changes what our patch says.
fn source(package: &Package) -> Result<PathBuf> {
    if package.sources.is_empty() {
        return Ok(ours(package.name));
    }
    let patch = ours(package.name).join("minux.patch");
    // Some need no changes.
    let changes = match patch.exists() {
        true => fs::read(&patch)?,
        false => Vec::new(),
    };
    let hash = hash([package.sha256.as_bytes(), &changes]);
    let name = format!("{}-{hash}", package.name);
    let directory = root().join("target/programs").join(name);
    let source = directory.join(package.directory);
    let top = package.directory.split('/').next().unwrap_or_default();
    let done = directory.join("patched");
    if done.exists() {
        return Ok(source);
    }
    println!("Downloading {}", package.directory);
    let mut result = Err("it has no sources".into());
    for url in package.sources {
        result = download(&directory, url, package.sha256);
        if result.is_ok() {
            break;
        }
    }
    result?;
    if !changes.is_empty() {
        qt::apply(&patch, &directory.join(top))?;
    }
    fs::write(done, "")?;
    Ok(source)
}

fn hash<const N: usize>(parts: [&[u8]; N]) -> String {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update(part);
    }
    format!("{:x}", hash.finalize())[..8].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn describes_hatpaks() {
        for (package, about) in HATPAKS.iter().zip(hatpaks()) {
            let (name, version) = about.unwrap();
            assert_eq!(name, package.name);
            // Ours can have another number behind that of its makers.
            let theirs = package.directory.split('/').next().unwrap();
            let theirs = theirs.rsplit_once('-').unwrap().1;
            assert!(version.starts_with(theirs), "{name}");
            let needs = fs::read_to_string(ours(name).join(format!("{name}.needs"))).unwrap();
            let needs = Needs::parse(&needs).unwrap();
            // Nothing in the list that nobody can allow.
            assert_eq!(needs.only().count(), needs.for_download().only().count());
        }
    }
}
