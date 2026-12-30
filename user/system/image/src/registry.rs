//! How to ask a registry for an image. See the
//! [specification](https://github.com/opencontainers/distribution-spec/blob/main/spec.md).

use alloc::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
    vec::Vec,
};
use serde_json::Value;
use system_core::recipe;

type Result<T> = core::result::Result<T, String>;

/// The kinds of manifests that this understands, for the header `Accept`.
pub const ACCEPT: &str = "Accept: application/vnd.oci.image.index.v1+json, \
    application/vnd.oci.image.manifest.v1+json, \
    application/vnd.docker.distribution.manifest.list.v2+json, \
    application/vnd.docker.distribution.manifest.v2+json";

/// Manifests are small.
pub const MAX_MANIFEST: usize = 4 << 20;

/// Where an image is, such as `ghcr.io/someone/example:latest`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    registry: String,
    path: String,
    /// Or a digest, which only ever means the same image.
    tag: String,
}

impl Reference {
    pub fn parse(text: &str) -> Result<Self> {
        let error = |why: &str| Err(format!("{text:?} isn't an image: {why}"));
        let (rest, digest) = match text.split_once('@') {
            Some((rest, digest)) => (rest, Some(digest)),
            None => (text, None),
        };
        if digest.is_some_and(|digest| !recipe::is_digest(digest)) {
            return error("what comes after the @ must be sha256: and 64 digits");
        }
        let Some((registry, path)) = rest.split_once('/') else {
            return error("it has to start with a registry, like ghcr.io/someone/example");
        };
        // Other tools guess one, and it isn't always the one that people mean.
        if !registry.contains(['.', ':']) {
            return error("it has to start with a registry, like ghcr.io/someone/example");
        }
        let (path, tag) = path.split_once(':').unwrap_or((path, "latest"));
        let fits = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-/".contains(&c);
        let parts_fit = path
            .split('/')
            .all(|part| part.starts_with(|c: char| c.is_ascii_alphanumeric()));
        if !path.bytes().all(fits) || !parts_fit {
            return error("the path can only have small letters, digits, and . _ - /");
        }
        let fits = |c: u8| c.is_ascii_alphanumeric() || b"._-".contains(&c);
        if tag.is_empty() || !tag.bytes().all(fits) {
            return error("the tag can only have letters, digits, and . _ -");
        }
        let (host, port) = registry.split_once(':').unwrap_or((registry, "443"));
        let fits = |c: u8| c.is_ascii_alphanumeric() || b".-".contains(&c);
        if host.is_empty() || !host.bytes().all(fits) || port.parse::<u16>().is_err() {
            return error("the registry's name makes no sense");
        }
        let new = Self {
            registry: registry.to_ascii_lowercase(),
            path: path.to_owned(),
            tag: digest.unwrap_or(tag).to_owned(),
        };
        match new.to_string().len() {
            ..=256 => Ok(new),
            _ => error("it's too long"),
        }
    }

    fn address(&self) -> String {
        // Docker's registry has another address than name, and its own images are in a
        // directory that nobody writes.
        let (registry, start) = match &*self.registry {
            "docker.io" if self.path.contains('/') => ("registry-1.docker.io", ""),
            "docker.io" => ("registry-1.docker.io", "library/"),
            registry => (registry, ""),
        };
        format!("https://{registry}/v2/{start}{}", self.path)
    }

    pub fn manifest(&self) -> String {
        self.manifest_of(&self.tag)
    }

    pub fn manifest_of(&self, digest: &str) -> String {
        format!("{}/manifests/{digest}", self.address())
    }

    pub fn blob(&self, digest: &str) -> String {
        format!("{}/blobs/{digest}", self.address())
    }

    /// The digest, if it names exactly one image.
    pub fn digest(&self) -> Option<&str> {
        Some(&*self.tag).filter(|tag| recipe::is_digest(tag))
    }
}

impl core::fmt::Display for Reference {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        let mark = if self.digest().is_some() { '@' } else { ':' };
        write!(f, "{}/{}{mark}{}", self.registry, self.path, self.tag)
    }
}

/// Where to ask for a token, from the header `WWW-Authenticate` of a registry that wants one.
/// Everyone gets one for a public image.
pub fn token_address(header: &str) -> Option<String> {
    let (kind, mut rest) = header.trim().split_once(' ')?;
    if !kind.eq_ignore_ascii_case("bearer") {
        return None;
    }
    let (mut realm, mut query) = (None, String::new());
    // A comma can also be in a value.
    while let Some((name, more)) = rest.split_once("=\"") {
        let (value, more) = more.split_once('"')?;
        rest = more;
        match name.trim_matches([' ', ',']) {
            "realm" => realm = Some(value),
            name @ ("service" | "scope") => {
                query += &format!("&{name}={}", escape(value));
            }
            _ => {}
        }
    }
    let realm = realm.filter(|realm| realm.starts_with("https://"))?;
    let mark = if realm.contains('?') { "&" } else { "?" };
    let query = query.trim_start_matches('&');
    Some(format!("{realm}{mark}{query}"))
}

fn escape(text: &str) -> String {
    let mut escaped = String::new();
    for byte in text.bytes() {
        match byte {
            b if b.is_ascii_alphanumeric() || b"-._~/:,".contains(&b) => {
                escaped.push(byte.into());
            }
            _ => escaped += &format!("%{byte:02X}"),
        }
    }
    escaped
}

/// The token in the answer to that.
pub fn parse_token(answer: &[u8]) -> Option<String> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let token = answer.get("token").or_else(|| answer.get("access_token"))?;
    let token = token.as_str()?;
    // It becomes a part of a header.
    let fits = !token.is_empty() && token.bytes().all(|c| c.is_ascii_graphic());
    fits.then(|| token.to_owned())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub digest: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Manifest {
    /// The real one for this kind of computer has this digest.
    Elsewhere(String),
    /// In the order in which they go on top of each other.
    Layers(Vec<Layer>),
}

impl Manifest {
    pub fn parse(text: &[u8]) -> Result<Self> {
        let nonsense = || "the image's manifest makes no sense".to_string();
        let manifest: Value = serde_json::from_slice(text).map_err(|_| nonsense())?;
        let digest = |part: &Value| {
            let digest = part["digest"].as_str();
            let digest = digest.filter(|text| recipe::is_digest(text));
            digest.map(ToOwned::to_owned).ok_or_else(nonsense)
        };
        if let Some(all) = manifest["manifests"].as_array() {
            let fits = |part: &&Value| match &part["platform"]["architecture"] {
                Value::Null => all.len() == 1,
                kind => kind == "amd64",
            };
            let found = all.iter().find(fits);
            let found = found.ok_or("the image isn't for this kind of computer")?;
            return Ok(Self::Elsewhere(digest(found)?));
        }
        let layers = manifest["layers"].as_array().ok_or_else(nonsense)?;
        let layers = layers.iter().map(|layer| {
            let kind = layer["mediaType"].as_str().unwrap_or_default();
            if kind.ends_with("zstd") {
                return Err("the image is packed with zstd, but Minux only knows gzip. \
                     Push it with `--compression-format gzip`"
                    .to_string());
            }
            Ok(Layer {
                digest: digest(layer)?,
                size: layer["size"].as_u64().ok_or_else(nonsense)?,
            })
        });
        let layers: Vec<_> = layers.collect::<Result<_>>()?;
        match layers.len() {
            1..=256 => Ok(Self::Layers(layers)),
            _ => Err(nonsense()),
        }
    }
}
