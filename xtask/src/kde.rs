//! KDE for Minux, with the Qt from [`crate::qt`].

use crate::{
    Entry, Result, entries,
    lxqt::{Parts, below, replace},
    qt, root,
};
use std::{collections::BTreeSet, path::PathBuf};

/// What init starts, in place of its own list.
pub const SERVICES: &str = include_str!("../services/kde");

/// What programs read from `/usr/share`. The rest is for building other programs.
const SHARED: &[&str] = &[
    "applications",
    "color-schemes",
    "config.kcfg",
    "desktop-directories",
    "dolphin",
    "icons",
    "kf6",
    "kio",
    "knotifications6",
    "plasma",
    "solid",
];

/// Builds what is missing.
pub fn parts() -> Result<Parts> {
    let ours = root().join("user/kde");
    let place = PathBuf::from(std::env::var_os("MINUX_KDE").ok_or("set MINUX_KDE")?);
    let tree = place.join("root");
    let prefix = tree.join("usr");
    let strip = |name: &'static str| -> Result<_> {
        let stripped = place.join(name).with_extension("stripped");
        qt::strip(&prefix.join("bin").join(name), &stripped)?;
        Ok((name, stripped))
    };
    let mut usr = Vec::new();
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
    let paths: BTreeSet<_> = usr.iter().map(|entry| entry.path.clone()).collect();
    // Without the one for `NAME-symbolic`, KDE takes the one for `NAME`.
    let has_twin = |path: &str| {
        let name = path.strip_suffix("-symbolic.svg");
        name.is_some_and(|name| paths.contains(&format!("{name}.svg")))
    };
    usr.retain(|entry| !is_spare(&entry.path) && !has_twin(&entry.path));
    let modules = entries(&prefix.join("lib/qml"))?;
    usr.extend(["lib", "lib/qml"].map(|path| Entry { path: path.to_owned(), contents: None }));
    usr.extend(below("lib/qml/", modules).into_iter().filter(|entry| {
        let end = entry.path.rsplit(['.', '/']).next().unwrap_or_default();
        entry.contents.is_none() || !["a", "o", "qmltypes"].contains(&end)
    }));
    // For KDE, there is only a type of file if it finds one of these by its name. What it
    // knows about them is in Qt.
    usr.extend(mime_types()?);
    let menus = entries(&tree.join("etc/xdg/menus"))?;
    let mut etc = below("etc/xdg/menus/", menus);
    etc.push(Entry { path: "etc/xdg/menus".to_owned(), contents: None });
    // The programs of Minux itself have their buttons from here.
    let ours_too = entries(&root().join("user/lxqt/files/usr/share/applications"))?;
    replace(&mut usr, below("share/applications/", ours_too));
    // KDE's settings that differ from what its programs do without any.
    replace(&mut usr, entries(&ours.join("files/usr"))?);
    replace(&mut etc, below("etc/", entries(&ours.join("files/etc"))?));
    Ok(Parts {
        usr,
        etc,
        programs: vec![strip("plasmashell")?],
        others: vec![strip("dolphin")?],
    })
}

/// An empty file for each type of file that Qt knows, in a directory for each kind.
fn mime_types() -> Result<Vec<Entry>> {
    let list = qt::source(&root().join("target"))?.join("src/corelib/mimetypes/3rdparty/tika-mimetypes.xml");
    let list = std::fs::read_to_string(list)?;
    let types = list.split("<mime-type type=\"").skip(1);
    let types: BTreeSet<_> = types
        .filter_map(|rest| rest.split('"').next())
        .filter(|name| !name.contains([';', ' ']) && name.split('/').count() == 2)
        .collect();
    let kinds: BTreeSet<_> = types.iter().filter_map(|name| name.split('/').next()).collect();
    let directories = kinds.iter().map(|kind| format!("share/mime/{kind}"));
    let directories = ["share/mime".to_owned()].into_iter().chain(directories);
    let files = types.iter().map(|name| Entry {
        path: format!("share/mime/{name}.xml"),
        contents: Some(Vec::new()),
    });
    Ok(directories.map(|path| Entry { path, contents: None }).chain(files).collect())
}

/// Whether this is an icon that nothing here needs. The file service has a limit, and
/// there are 28000.
fn is_spare(path: &str) -> bool {
    let Some(path) = path.strip_prefix("share/icons/") else {
        return false;
    };
    // The dark ones are for a dark theme. The others are for screens with more pixels per
    // inch, or for sizes that are drawn from the next one.
    const SPARE: &[&str] = &[
        "breeze/actions/12",
        "breeze/actions/48",
        "breeze/actions/64",
        "breeze/places/96",
        "breeze/status/64",
    ];
    let is_below = |start: &&str| path.strip_prefix(*start).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
    path.starts_with("breeze-dark") || path.contains("@2x") || path.contains("@3x") || SPARE.iter().any(|s| is_below(&s))
}
