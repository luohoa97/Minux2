//! Doom as a `.hatpak`, with the free game data. `user/doom` has the rest.

use crate::{Entry, Result, build, built, download, root};
use hatpak_core::{About, NEEDS};
use std::{fs, path::PathBuf};

const FREEDOOM_VERSION: &str = "0.13.0";
const FREEDOOM_SHA256: &str = "3f9b264f3e3ce503b4fb7f6bdcb1f419d93c7b546f4df3e874dd878db9688f59";

/// Its name and version.
pub fn about() -> Result<(&'static str, String)> {
    let about = fs::read_to_string(root().join("user/doom/about"))?;
    let about = About::parse(&about).map_err(|why| format!("doom: {why}"))?;
    Ok(("doom", about.version.to_owned()))
}

/// Builds it, and returns the files for its `.hatpak`.
pub fn hatpak() -> Result<Vec<Entry>> {
    build(&["doom"])?;
    let ours = root().join("user/doom");
    let data = data()?;
    let files = [
        ("about".to_owned(), ours.join("about")),
        ("bin/doom".to_owned(), built("doom")),
        (format!("{NEEDS}/doom.needs"), ours.join("hatpak.needs")),
        (
            "share/applications/doom.desktop".to_owned(),
            ours.join("doom.desktop"),
        ),
        ("share/icons/doom.png".to_owned(), ours.join("icon.png")),
        (
            "share/doom/license.txt".to_owned(),
            data.with_file_name("COPYING.txt"),
        ),
        ("share/doom/freedoom1.wad".to_owned(), data),
    ];
    let read = |(path, file): (String, PathBuf)| {
        let contents = fs::read(&file).map_err(|why| format!("{}: {why}", file.display()))?;
        let contents = Some(contents);
        Ok(Entry { path, contents })
    };
    files.into_iter().map(read).collect()
}

/// Downloads the game data once and returns where it is. Its license is beside it.
pub fn data() -> Result<PathBuf> {
    let dir = root().join(format!("target/freedoom-{FREEDOOM_VERSION}"));
    if !dir.exists() {
        println!("Downloading Freedoom {FREEDOOM_VERSION}, about 24 MB");
    }
    let dir = download(
        &dir,
        &format!(
            "https://github.com/freedoom/freedoom/releases/download/v{FREEDOOM_VERSION}/freedoom-{FREEDOOM_VERSION}.zip"
        ),
        FREEDOOM_SHA256,
    )?;
    Ok(dir
        .join(format!("freedoom-{FREEDOOM_VERSION}"))
        .join("freedoom1.wad"))
}
