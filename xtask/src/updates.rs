//! What the test of `system` needs: a small system on a disk, and images of newer ones in the
//! registry of the fake internet.

use crate::{
    Entry, FISH, HEADLESS_OPTIONS, Result, distro::Distro, install, new_version, oci, system, usr,
};
use flate2::{Compression, write::GzEncoder};
use internet::registry::{Images, add_images};
use sha2::{Digest, Sha256};
use signed::Statement;
use std::{collections::HashMap, io::Write, path::PathBuf};

/// Nothing else uses this key.
const PRIVATE: [u8; 32] = [21; 32];
/// Someone else's.
const OTHER: [u8; 32] = [22; 32];

/// Only what the test uses, so that it doesn't take long to download.
fn is_kept(path: &str) -> bool {
    let name = path.strip_prefix("bin/");
    let name = name.or_else(|| path.strip_prefix("share/needs/")?.strip_suffix(".needs"));
    let others = ["lib", "share/fish", "share/certificates", "share/terminfo"];
    match name {
        Some(name) => {
            // Fish wants the last two.
            ["system", "cat", "curl", "reboot", "mkdir", "uname"].contains(&name)
        }
        None => others.iter().any(|start| path.starts_with(start)),
    }
}

/// A system that calls itself so.
fn small(name: &str) -> Result<Distro> {
    let mut usr = usr(false)?;
    usr.retain(|entry| entry.contents.is_none() || is_kept(&entry.path));
    for entry in &mut usr {
        if entry.path == "lib/os-release" {
            entry.contents = Some(format!("PRETTY_NAME=\"{name}\"\n").into());
        }
    }
    let mut system = system(FISH, usr, Some(internet::authority()))?;
    system.mode = "headless".into();
    Ok(system)
}

/// One that could never start, for those that nobody installs.
fn tiny(name: &str) -> Distro {
    Distro {
        mode: "headless".into(),
        key: None,
        signature: None,
        image: None,
        boot: system_core::FIRST
            .map(|name| (name.into(), name.into()))
            .into(),
        usr: vec![
            Entry {
                path: "lib".into(),
                contents: None,
            },
            Entry {
                path: "lib/os-release".into(),
                contents: Some(format!("PRETTY_NAME=\"{name}\"\n").into()),
            },
        ],
        rest: Vec::new(),
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{}", signed::to_hex(&Sha256::digest(bytes)))
}

#[derive(Default)]
struct Registry {
    manifests: HashMap<String, Vec<u8>>,
    layers: HashMap<String, Vec<u8>>,
}

impl Registry {
    fn add_layer(&mut self, tree: &oci::Tree) -> Result<serde_json::Value> {
        let mut packed = GzEncoder::new(Vec::new(), Compression::fast());
        packed.write_all(&oci::layer(tree)?)?;
        let packed = packed.finish()?;
        let digest = digest(&packed);
        let layer = serde_json::json!({
            "mediaType": "application/vnd.oci.image.layer.v1.tar+gzip",
            "digest": digest,
            "size": packed.len(),
        });
        self.layers.insert(digest, packed);
        Ok(layer)
    }

    /// Adds an image, signed or not, the way that people make them: the signature comes in a
    /// layer of its own.
    fn add(&mut self, name: &str, mut distro: Distro, key: Option<(&[u8; 32], u64)>) -> Result<()> {
        distro.key = key.map(|(private, _)| signed::public_key(private));
        let title = format!("{} {}", distro.name(), key.map_or(0, |(_, number)| number));
        let options = system_image::distro::mode_options(&distro.mode)?;
        let tree = distro.into_tree(crate::distro::DEFAULT_SERVICES);
        let mut layers = vec![self.add_layer(&tree)?];
        if let Some((private, number)) = key {
            let distro = crate::distro::from_tree(&tree)?;
            let statement = Statement {
                title: &title,
                number,
                hash: new_version(options, distro, &title)?.hash,
            };
            let signature = statement.sign(private).ok_or("the title makes no sense")?;
            let path = "usr/lib/minux/signature".to_owned();
            let node = oci::Node::File(signature.into());
            layers.push(self.add_layer(&[(path, node)].into())?);
        }
        let manifest = serde_json::json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.manifest.v1+json",
            "layers": layers,
        });
        let manifest = manifest.to_string().into_bytes();
        // Most images are for several kinds of computers.
        let digest = digest(&manifest);
        let index = serde_json::json!({
            "schemaVersion": 2,
            "mediaType": "application/vnd.oci.image.index.v1+json",
            "manifests": [
                { "digest": "sha256:0", "platform": { "architecture": "arm64", "os": "linux" } },
                { "digest": digest, "platform": { "architecture": "amd64", "os": "linux" } },
            ],
        });
        let (path, _) = name.split_once(':').ok_or("the image has no tag")?;
        self.manifests.insert(format!("{path}:{digest}"), manifest);
        self.manifests
            .insert(name.to_owned(), index.to_string().into());
        Ok(())
    }
}

/// Makes the disk, which has a system that nobody signed, and fills the registry.
pub fn disk_for_test(name: &str) -> Result<PathBuf> {
    let mut registry = Registry::default();
    registry.add("system:0", small("Minux one")?, Some((&PRIVATE, 10)))?;
    registry.add("system:1", small("Minux two")?, Some((&PRIVATE, 20)))?;
    registry.add("unsigned:0", tiny("Nobody's"), None)?;
    registry.add("foreign:0", tiny("Someone else's"), Some((&OTHER, 30)))?;
    registry.add("old:0", tiny("Minux old"), Some((&PRIVATE, 5)))?;
    let Registry { manifests, layers } = registry;
    add_images(Images { manifests, layers });
    let version = new_version(HEADLESS_OPTIONS, small("Minux zero")?, "Minux zero")?;
    // So that the test sees the menu.
    let (disk, _) = install(name, version, "serial: yes\n")?;
    Ok(disk)
}
