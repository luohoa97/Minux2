//! Container images, in the files that Podman and Docker load and save.
//!
//! An image is a stack of layers. Each is a tar archive with the files that it adds, and
//! empty files with special names for those that it removes. See the
//! [specification](https://github.com/opencontainers/image-spec/blob/main/layer.md).

use crate::Result;
use flate2::read::GzDecoder;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    io::{Cursor, Read},
    path::Path,
};
use tar::EntryType;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Directory,
    File(Vec<u8>),
    /// Where a symbolic link leads.
    Link(String),
}

/// All files of an image, by their paths without a slash at the start. A directory always
/// comes before what is in it.
pub type Tree = BTreeMap<String, Node>;

/// In front of the name of a file that a layer removes.
const REMOVED: &str = ".wh.";
/// A layer with this in a directory removes everything that was in there.
const ALL_REMOVED: &str = ".wh..wh..opq";

const TOO_LARGE: u64 = 1 << 32;

/// Writes an image for `podman load` or `docker load`.
pub fn write(path: &Path, name: &str, layers: &[Vec<u8>]) -> Result<()> {
    let new = path.with_extension("tar.new");
    let mut archive = tar::Builder::new(fs::File::create(&new)?);
    // Puts something under its own hash, and describes it.
    let mut add = |kind: &str, contents: &[u8]| -> Result<Value> {
        let hash = hash(contents);
        append(&mut archive, &format!("blobs/sha256/{hash}"), contents)?;
        Ok(json!({
            "mediaType": format!("application/vnd.oci.image.{kind}"),
            "digest": format!("sha256:{hash}"),
            "size": contents.len(),
        }))
    };
    let mut described = Vec::new();
    for layer in layers {
        described.push(add("layer.v1.tar", layer)?);
    }
    let digests: Vec<_> = described.iter().map(|layer| &layer["digest"]).collect();
    // Podman counts these when it adds more layers.
    let history = vec![json!({ "created_by": "cargo xtask base" }); layers.len()];
    let config = json!({
        "architecture": "amd64",
        // It isn't, but the tools refuse to build on systems that they don't know.
        "os": "linux",
        "config": {},
        "rootfs": { "type": "layers", "diff_ids": digests },
        "history": history,
    });
    let config = add("config.v1+json", config.to_string().as_bytes())?;
    let manifest = json!({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.manifest.v1+json",
        "config": config,
        "layers": described,
    });
    let mut manifest = add("manifest.v1+json", manifest.to_string().as_bytes())?;
    manifest["annotations"] = json!({
        "io.containerd.image.name": name,
        "org.opencontainers.image.ref.name": name,
    });
    let index = json!({ "schemaVersion": 2, "manifests": [manifest] });
    let place = |part: &Value| {
        part["digest"]
            .as_str()
            .unwrap_or("")
            .replace("sha256:", "blobs/sha256/")
    };
    // For Docker, which has its own format.
    let docker = json!([{
        "Config": place(&config),
        "RepoTags": [name],
        "Layers": described.iter().map(place).collect::<Vec<_>>(),
    }]);
    append(&mut archive, "index.json", index.to_string().as_bytes())?;
    append(&mut archive, "manifest.json", docker.to_string().as_bytes())?;
    append(
        &mut archive,
        "oci-layout",
        br#"{"imageLayoutVersion":"1.0.0"}"#,
    )?;
    archive.finish()?;
    fs::rename(new, path)?;
    Ok(())
}

fn append<W: std::io::Write>(
    archive: &mut tar::Builder<W>,
    name: &str,
    contents: &[u8],
) -> Result<()> {
    let mut header = tar::Header::new_ustar();
    header.set_size(contents.len() as u64);
    header.set_mode(0o644);
    Ok(archive.append_data(&mut header, name, contents)?)
}

/// Packs files into a layer. Nothing about this computer gets in, such as who built it.
pub fn layer(tree: &Tree) -> Result<Vec<u8>> {
    let mut archive = tar::Builder::new(Vec::new());
    for (path, node) in tree {
        let mut header = tar::Header::new_gnu();
        header.set_mode(0o755);
        header.set_size(0);
        match node {
            Node::Directory => {
                header.set_entry_type(EntryType::Directory);
                archive.append_data(&mut header, format!("{path}/"), &[][..])?;
            }
            Node::File(contents) => {
                header.set_mode(0o644);
                header.set_size(contents.len() as u64);
                archive.append_data(&mut header, path, &contents[..])?;
            }
            Node::Link(to) => {
                header.set_entry_type(EntryType::Symlink);
                archive.append_link(&mut header, path, to)?;
            }
        }
    }
    Ok(archive.into_inner()?)
}

/// Reads an image that `podman save` or `docker save` wrote, or [`write`].
pub fn read(path: &Path) -> Result<Tree> {
    let mut files = HashMap::new();
    let mut archive = tar::Archive::new(fs::File::open(path)?);
    for file in archive.entries()? {
        let mut file = file?;
        if file.header().entry_type().is_file() {
            let name = clean(&file.path_bytes())?;
            files.insert(name, contents(&mut file)?);
        }
    }
    let file = |name: &str| files.get(name).ok_or(format!("the image has no {name}"));
    let mut tree = Tree::new();
    if files.contains_key("index.json") {
        let blob = |part: &Value| {
            let digest = part["digest"].as_str().unwrap_or_default();
            let expected = digest
                .strip_prefix("sha256:")
                .ok_or("a hash isn't SHA-256")?;
            let contents = file(&format!("blobs/sha256/{expected}"))?;
            match hash(contents) == expected {
                true => Ok::<_, Box<dyn std::error::Error + Send + Sync>>(contents),
                false => Err(format!("{digest} in the image is damaged").into()),
            }
        };
        let mut manifest: Value = serde_json::from_slice(file("index.json")?)?;
        // An index can lead to others, for example with one image for each kind of CPU.
        for _ in 0..4 {
            let Some(all) = manifest["manifests"].as_array() else {
                break;
            };
            let fits = |part: &&Value| {
                let cpu = part["platform"]["architecture"].as_str();
                cpu.is_none_or(|cpu| cpu == "amd64")
            };
            let next = all.iter().find(fits).ok_or("the image isn't for x86-64")?;
            manifest = serde_json::from_slice(blob(next)?)?;
        }
        for layer in manifest["layers"]
            .as_array()
            .ok_or("the image has no layers")?
        {
            apply(&mut tree, blob(layer)?)?;
        }
    } else {
        let manifest: Value = serde_json::from_slice(file("manifest.json")?)?;
        let layers = manifest[0]["Layers"].as_array();
        for layer in layers.ok_or("the image has no layers")? {
            apply(&mut tree, file(layer.as_str().unwrap_or_default())?)?;
        }
    }
    Ok(tree)
}

/// Puts a layer on top of others.
fn apply(tree: &mut Tree, layer: &[u8]) -> Result<()> {
    let unpacked;
    let layer = match layer {
        [0x1f, 0x8b, ..] => {
            let mut all = Vec::new();
            GzDecoder::new(layer)
                .take(TOO_LARGE)
                .read_to_end(&mut all)?;
            unpacked = all;
            &unpacked
        }
        [0x28, 0xb5, 0x2f, 0xfd, ..] => {
            return Err(
                "the image is compressed with zstd, which this can't read. Save it with gzip"
                    .into(),
            );
        }
        layer => layer,
    };
    // What a layer removes was always in one before, never in itself, also if it comes
    // after files with the same names.
    for file in tar::Archive::new(Cursor::new(layer)).entries()? {
        let path = clean(&file?.path_bytes())?;
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", &path));
        if name == ALL_REMOVED {
            remove_inside(tree, directory);
        } else if let Some(name) = name.strip_prefix(REMOVED) {
            let path = match directory {
                "" => name.to_owned(),
                _ => format!("{directory}/{name}"),
            };
            remove_inside(tree, &path);
            tree.remove(&path);
        }
    }
    for file in tar::Archive::new(Cursor::new(layer)).entries()? {
        let mut file = file?;
        let path = clean(&file.path_bytes())?;
        let name = path.rsplit('/').next().unwrap_or_default();
        if path.is_empty() || name.starts_with(REMOVED) {
            continue;
        }
        let kind = file.header().entry_type();
        let link = || -> Result<String> {
            let link = file.link_name_bytes().ok_or("a link leads nowhere")?;
            Ok(str::from_utf8(&link)?.to_owned())
        };
        let node = match kind {
            EntryType::Directory => Node::Directory,
            EntryType::Symlink => Node::Link(link()?),
            // Another name for a file that was there before.
            EntryType::Link => {
                let other = clean(link()?.as_bytes())?;
                let other = tree.get(&other);
                other.ok_or(format!("{path} is a link to nothing"))?.clone()
            }
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => {
                Node::File(contents(&mut file)?)
            }
            // Nothing in Minux could use devices or pipes.
            _ => continue,
        };
        // Some tools leave them out.
        for (i, _) in path.match_indices('/') {
            let parent = tree.entry(path[..i].to_owned()).or_insert(Node::Directory);
            if *parent != Node::Directory {
                return Err(format!("{path} is in something that isn't a directory").into());
            }
        }
        if node != Node::Directory {
            remove_inside(tree, &path);
        }
        tree.insert(path, node);
    }
    Ok(())
}

fn remove_inside(tree: &mut Tree, directory: &str) {
    match directory {
        "" => tree.clear(),
        _ => {
            let start = format!("{directory}/");
            tree.retain(|path, _| !path.starts_with(&start));
        }
    }
}

fn contents(file: &mut tar::Entry<impl Read>) -> Result<Vec<u8>> {
    let mut contents = Vec::new();
    file.take(TOO_LARGE).read_to_end(&mut contents)?;
    Ok(contents)
}

/// A path without what makes no difference.
fn clean(path: &[u8]) -> Result<String> {
    let path = str::from_utf8(path).map_err(|_| "a file's name isn't UTF-8")?;
    let parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
    let parts: Vec<_> = parts.collect();
    if parts.contains(&"..") {
        return Err(format!("{path:?} leads out of the image").into());
    }
    Ok(parts.join("/"))
}

fn hash(contents: &[u8]) -> String {
    let hash = Sha256::digest(contents);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(text: &str) -> Node {
        Node::File(text.into())
    }

    fn tree(files: &[(&str, Node)]) -> Tree {
        let files = files.iter().cloned();
        files.map(|(path, node)| (path.into(), node)).collect()
    }

    fn stack(layers: &[&[(&str, Node)]]) -> Result<Tree> {
        let mut all = Tree::new();
        for files in layers {
            apply(&mut all, &layer(&tree(files))?)?;
        }
        Ok(all)
    }

    #[test]
    fn stacks_layers() {
        let all = stack(&[
            &[
                ("etc/a", file("1")),
                ("etc/b", file("1")),
                ("usr/x/deep/c", file("1")),
                ("usr/y/d", file("1")),
                ("usr/z/e", file("1")),
            ],
            &[
                ("etc/a", file("2")),
                ("etc/.wh.b", file("")),
                ("usr/.wh.x", file("")),
                // Only what was there before, not the new file beside it.
                ("usr/y/.wh..wh..opq", file("")),
                ("usr/y/!first", file("2")),
                ("usr/y/new", file("2")),
                // A file in place of a directory.
                ("usr/z", file("2")),
            ],
        ]);
        let expected = tree(&[
            ("etc", Node::Directory),
            ("etc/a", file("2")),
            ("usr", Node::Directory),
            ("usr/y", Node::Directory),
            ("usr/y/!first", file("2")),
            ("usr/y/new", file("2")),
            ("usr/z", file("2")),
        ]);
        assert_eq!(all.unwrap(), expected);
    }

    #[test]
    fn follows_hard_links() {
        let mut archive = tar::Builder::new(Vec::new());
        append(&mut archive, "./usr/a", b"text").unwrap();
        let mut header = tar::Header::new_ustar();
        header.set_entry_type(EntryType::Link);
        header.set_size(0);
        archive.append_link(&mut header, "usr/b", "usr/a").unwrap();
        let mut all = Tree::new();
        apply(&mut all, &archive.into_inner().unwrap()).unwrap();
        assert_eq!(all["usr/b"], file("text"));
    }

    #[test]
    fn refuses_nonsense() {
        assert!(clean(b"usr/../../etc").is_err());
        assert_eq!(clean(b"./usr//bin/").unwrap(), "usr/bin");
        assert!(stack(&[&[("a", file(""))], &[("a/b", file(""))]]).is_err());
        assert!(apply(&mut Tree::new(), &[0x28, 0xb5, 0x2f, 0xfd]).is_err());
    }

    #[test]
    fn reads_what_it_writes() {
        let path = std::env::temp_dir().join(format!("oci-{}.tar", std::process::id()));
        let first = tree(&[("usr", Node::Directory), ("usr/a", file("some text"))]);
        let second = tree(&[("usr", Node::Directory), ("usr/.wh.a", file(""))]);
        write(&path, "localhost/a:latest", &[layer(&first).unwrap()]).unwrap();
        assert_eq!(read(&path).unwrap(), first);
        let both = [layer(&first).unwrap(), layer(&second).unwrap()];
        write(&path, "localhost/a:latest", &both).unwrap();
        assert_eq!(read(&path).unwrap(), tree(&[("usr", Node::Directory)]));
        // Damage to a layer.
        let mut data = fs::read(&path).unwrap();
        let place = data
            .windows(9)
            .position(|part| part == b"some text")
            .unwrap();
        data[place] ^= 1;
        fs::write(&path, data).unwrap();
        assert!(read(&path).unwrap_err().to_string().contains("damaged"));
        fs::remove_file(path).unwrap();
    }
}
