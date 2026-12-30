//! A registry for container images, which works like the large ones: it wants a token, which
//! everyone gets, and sends whoever wants a layer to another server.
//!
//! [`Images`] has what is in it. In `/v2/cut/...` are the same images as in `/v2/test/...`,
//! but no layer gets there completely, and in `/v2/changed/...` each has another byte where
//! only the hash can show it.

use std::{collections::HashMap, sync::OnceLock};

const TOKEN: &str = "everyone-gets-this";

pub struct Images {
    /// Manifests by the name and the tag, such as `system:1`.
    pub manifests: HashMap<String, Vec<u8>>,
    /// Layers by their digest.
    pub layers: HashMap<String, Vec<u8>>,
}

static IMAGES: OnceLock<Images> = OnceLock::new();

/// Fills the registry. This only works once.
pub fn add_images(images: Images) {
    assert!(IMAGES.set(images).is_ok(), "nobody added images before");
}

pub(crate) struct Answer {
    /// Can have headers after it.
    pub status: String,
    pub body: Vec<u8>,
    /// Hangs up in the middle.
    pub is_cut: bool,
}

/// Answers for the paths of a registry. `updates` counts how often someone published a new
/// version of what the tag `latest` means, which `/publish` does.
pub(crate) fn answer(path: &str, request: &str, updates: &mut usize) -> Option<Answer> {
    let answer = |status: &str, body: &[u8]| {
        Some(Answer {
            status: status.to_owned(),
            body: body.to_vec(),
            is_cut: false,
        })
    };
    let token = request.lines().find_map(|line| {
        let (name, value) = line.split_once(": ")?;
        name.eq_ignore_ascii_case("authorization").then_some(value)
    });
    if path == "/publish" {
        *updates += 1;
        return answer("200 OK", b"There is a new version\n");
    }
    if path.starts_with("/token?") {
        let is_right = path.contains("service=example.com") && path.contains("scope=repository:");
        return match is_right && token.is_none() {
            true => answer("200 OK", format!("{{\"token\":\"{TOKEN}\"}}").as_bytes()),
            false => answer("400 Bad Request", b""),
        };
    }
    if let Some(rest) = path.strip_prefix("/layers/") {
        // The other server must never see the token.
        if token.is_some() {
            return answer("400 Bad Request", b"");
        }
        let (owner, digest) = rest.split_once('/')?;
        let mut body = IMAGES.get()?.layers.get(digest)?.clone();
        match owner {
            "cut" => body.truncate(body.len() / 2),
            // In gzip's header, that's a part of the time.
            "changed" => body[4] ^= 1,
            _ => {}
        }
        return Some(Answer {
            status: "200 OK".to_owned(),
            body,
            is_cut: owner == "cut",
        });
    }
    let rest = path.strip_prefix("/v2/")?;
    let (owner, rest) = rest.split_once('/')?;
    if token != Some(&format!("Bearer {TOKEN}")) {
        let name = rest.split('/').next()?;
        return answer(
            &format!(
                "401 Unauthorized\r\nWWW-Authenticate: Bearer \
                 realm=\"https://www.example.com/token\",service=\"example.com\",\
                 scope=\"repository:{owner}/{name}:pull\""
            ),
            b"{\"errors\":[{\"code\":\"UNAUTHORIZED\"}]}",
        );
    }
    let images = IMAGES.get()?;
    if let Some((name, tag)) = rest.split_once("/manifests/") {
        let tag = match tag {
            "latest" => updates.to_string(),
            tag => tag.to_owned(),
        };
        return match images.manifests.get(&format!("{name}:{tag}")) {
            Some(manifest) => answer("200 OK", manifest),
            None => answer("404 Not Found", b""),
        };
    }
    let (_, digest) = rest.split_once("/blobs/")?;
    let status = format!(
        "307 Temporary Redirect\r\nLocation: https://www.example.com/layers/{owner}/{digest}"
    );
    answer(&status, b"")
}
