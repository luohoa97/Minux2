//! KDE for Minux, with the Qt from [`crate::qt`].

use crate::{
    Entry, Result, entries,
    lxqt::{Parts, below, replace},
    qt, root,
};
use std::path::PathBuf;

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
    let mut programs = Vec::new();
    for name in ["dolphin", "plasmashell"] {
        let stripped = place.join(name).with_extension("stripped");
        qt::strip(&prefix.join("bin").join(name), &stripped)?;
        programs.push((name, stripped));
    }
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
    usr.retain(|entry| !is_spare(&entry.path));
    let modules = entries(&prefix.join("lib/qml"))?;
    usr.extend(["lib", "lib/qml"].map(|path| Entry { path: path.to_owned(), contents: None }));
    usr.extend(below("lib/qml/", modules).into_iter().filter(|entry| {
        let end = entry.path.rsplit(['.', '/']).next().unwrap_or_default();
        entry.contents.is_none() || !["a", "o", "qmltypes"].contains(&end)
    }));
    let mut etc = Vec::new();
    // KDE's settings that differ from what its programs do without any.
    replace(&mut usr, entries(&ours.join("files/usr"))?);
    replace(&mut etc, below("etc/", entries(&ours.join("files/etc"))?));
    Ok(Parts {
        usr,
        etc,
        programs,
        others: Vec::new(),
    })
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
