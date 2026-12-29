//! The files with the keys that sign a distro's versions.

use crate::Result;
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

/// In front of a private key, so that nobody takes it for a public one.
const PRIVATE: &str = "minux private key, never share this: ";

/// Makes a new private key, and beside it a file with the public one. Returns that path.
pub fn create(path: &Path) -> Result<PathBuf> {
    let directory = match path.parent() {
        Some(parent) if parent != Path::new("") => parent,
        _ => Path::new("."),
    };
    let directory = fs::canonicalize(directory)?;
    if directory
        .ancestors()
        .any(|above| above.join(".git").exists())
    {
        return Err(
            "that's in a Git repository, where a private key could get published. \
             Choose a place outside of it"
                .into(),
        );
    }
    let mut private = [0; 32];
    File::open("/dev/urandom")?.read_exact(&mut private)?;
    // Never in place of another key: nothing could replace that.
    let new = |path: &Path, mode| {
        let mut options = File::options();
        let file = options.write(true).create_new(true).mode(mode).open(path);
        file.map_err(|error| format!("{}: {error}", path.display()))
    };
    let public = path.with_added_extension("pub");
    if public.exists() {
        return Err(format!("{} exists already", public.display()).into());
    }
    let mut file = new(path, 0o600)?;
    file.write_all(private_text(&private).as_bytes())?;
    file.sync_all()?;
    let key = signed::to_hex(&signed::public_key(&private));
    writeln!(new(&public, 0o644)?, "{key}")?;
    Ok(public)
}

pub fn private_text(private: &[u8; 32]) -> String {
    format!("{PRIVATE}{}\n", signed::to_hex(private))
}

pub fn read_private(path: &Path) -> Result<[u8; 32]> {
    let text = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let key = text.trim().strip_prefix(PRIVATE.trim_end());
    let key = key.and_then(|key| signed::from_hex(key.trim()));
    Ok(key.ok_or_else(|| format!("{} isn't a private key", path.display()))?)
}

pub fn parse_public(text: &str) -> Result<signed::Key> {
    if text.contains(PRIVATE.trim_end()) {
        return Err("the image has the private key instead of the public one. \
             Whoever got this image can sign as you, so make a new key"
            .into());
    }
    Ok(signed::from_hex(text.trim()).ok_or("the key in the image makes no sense")?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn makes_keys() {
        let directory = std::env::temp_dir().join(format!("keys-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        let path = directory.join("some.key");
        let public = create(&path).unwrap();
        assert_eq!(public, directory.join("some.key.pub"));
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        let private = read_private(&path).unwrap();
        let text = fs::read_to_string(&public).unwrap();
        assert_eq!(parse_public(&text).unwrap(), signed::public_key(&private));
        assert!(read_private(&public).is_err());
        // It keeps the first one.
        assert!(create(&path).is_err());
        assert_eq!(read_private(&path).unwrap(), private);

        fs::create_dir(directory.join(".git")).unwrap();
        assert!(create(&directory.join("other.key")).is_err());
        assert!(!directory.join("other.key").exists());
        fs::remove_dir_all(directory).unwrap();
    }
}
