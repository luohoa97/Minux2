//! Distros: systems that others make from the Minux base image, with ordinary tools for
//! container images.
//!
//! An image has `/usr`, `/etc` with the default settings, and `/var` for an empty disk.
//! What the bootloader needs is in there too, in [`BOOT`], and [`MODE`] says what Minux
//! starts. None of that shows up when it runs.

use crate::layers::{Node, Tree};
use alloc::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
    vec::Vec,
};

use system_core::{FIRST, MODES, menu, recipe};

type Result<T> = core::result::Result<T, String>;

/// Something that stands for the contents of a file.
pub trait Contents: Clone {
    /// The bytes. Only small files that say something about the distro must have them here.
    fn bytes(&self) -> Option<&[u8]>;
}

impl Contents for Vec<u8> {
    fn bytes(&self) -> Option<&[u8]> {
        Some(self)
    }
}

/// A file, or a directory if it has no contents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry<C> {
    pub path: String,
    pub contents: Option<C>,
}

/// The kernel and the files that the bootloader loads with it.
const BOOT: &str = "usr/lib/minux/boot";
/// One of the modes of `cargo xtask run`.
const MODE: &str = "usr/lib/minux/mode";
/// The public key for its versions, if they are signed.
const KEY: &str = "usr/lib/minux/key";
/// The signature for exactly this image. It can't be a part of what it's for.
const SIGNATURE: &str = "usr/lib/minux/signature";
/// Where newer versions are, such as `ghcr.io/someone/example:latest`.
const IMAGE: &str = "usr/lib/minux/image";
/// Its own list of services, instead of the desktop's.
const SERVICES: &str = "usr/lib/minux/services";
/// What the bootloader calls that.
const SERVICES_NAME: &str = "services";
/// The desktop's list, for distros to start from. Nothing reads it.
const DEFAULT_SERVICES: &str = "usr/lib/minux/services.default";
const HIDDEN: &str = "usr/lib/minux";

/// Some tools leave things there while they build.
const IGNORED: [&str; 5] = ["dev", "proc", "run", "sys", "tmp"];

/// Whether the contents of this file are needed to understand an image, and not only to have
/// its hash.
pub fn is_read(path: &str) -> bool {
    !path.starts_with("usr/")
        || path == "usr/lib/os-release"
        || inside(path, HIDDEN).is_some() && inside(path, BOOT).is_none()
}

/// In front of a private key, so that nobody takes it for a public one.
pub const PRIVATE_KEY: &str = "minux private key, never share this: ";

/// Reads a file with a public key.
pub fn parse_key(text: &str) -> Result<signed::Key> {
    if text.contains(PRIVATE_KEY.trim_end()) {
        return Err("the image has the private key instead of the public one. \
             Whoever got this image can sign as you, so make a new key"
            .into());
    }
    signed::from_hex(text.trim()).ok_or("the key in the image makes no sense".into())
}

/// The options for the kernel that start this.
pub fn mode_options(mode: &str) -> Result<&'static str> {
    let found = MODES.iter().find(|(name, _)| *name == mode);
    let names = MODES.map(|(name, _)| name).join(", ");
    let error = || format!("/{MODE} has {mode:?}, but must be one of: {names}");
    Ok(found.ok_or_else(error)?.1)
}

pub struct Distro<C> {
    pub mode: String,
    pub key: Option<signed::Key>,
    pub signature: Option<String>,
    /// Where newer versions are.
    pub image: Option<String>,
    /// Starts with [`FIRST`].
    pub boot: Vec<(String, C)>,
    /// Paths go from `/usr`.
    pub usr: Vec<Entry<C>>,
    /// `/etc` and `/var`. Paths go from the top.
    pub rest: Vec<Entry<C>>,
}

impl Distro<Vec<u8>> {
    /// `services` is the list that distros can start from.
    pub fn into_tree(self, services: &str) -> Tree<Vec<u8>> {
        let mut tree = Tree::new();
        for path in ["usr", "usr/lib", HIDDEN, BOOT] {
            tree.insert(path.into(), Node::Directory);
        }
        tree.insert(MODE.into(), Node::File(format!("{}\n", self.mode).into()));
        if let Some(key) = self.key {
            let key = format!("{}\n", system_core::Hex(&key));
            tree.insert(KEY.into(), Node::File(key.into()));
        }
        for (path, text) in [(SIGNATURE, self.signature), (IMAGE, self.image)] {
            if let Some(text) = text {
                tree.insert(path.into(), Node::File(text.into()));
            }
        }
        tree.insert(DEFAULT_SERVICES.into(), Node::File(services.into()));
        for (name, contents) in self.boot {
            let path = match &*name {
                SERVICES_NAME => SERVICES.into(),
                _ => format!("{BOOT}/{name}"),
            };
            tree.insert(path, Node::File(contents));
        }
        let usr = self.usr.into_iter().map(|entry| Entry {
            path: format!("usr/{}", entry.path),
            ..entry
        });
        for Entry { path, contents } in usr.chain(self.rest) {
            for (i, _) in path.match_indices('/') {
                let parent = path[..i].to_owned();
                tree.entry(parent).or_insert(Node::Directory);
            }
            tree.insert(path, contents.map_or(Node::Directory, Node::File));
        }
        tree
    }
}

impl<C: Contents> Distro<C> {
    pub fn from_tree(tree: &Tree<C>) -> Result<Self> {
        let mut distro = Self {
            mode: String::new(),
            key: None,
            signature: None,
            image: None,
            boot: Vec::new(),
            usr: Vec::new(),
            rest: Vec::new(),
        };
        for name in FIRST {
            let missing =
                "the image has no kernel. Does it start with `FROM localhost/minux-base`?";
            let contents = read(tree, &format!("{BOOT}/{name}"))?.ok_or(missing)?;
            distro.boot.push((name.into(), contents));
        }
        for path in tree.keys() {
            let top = path.split('/').next().unwrap_or_default();
            if IGNORED.contains(&top) {
                continue;
            }
            // Everything else is somewhere below these.
            let contents = read(tree, path)?;
            if !matches!(top, "usr" | "etc" | "var") {
                if contents.is_some() {
                    return Err(format!(
                        "/{path} can't be in Minux, which only has /usr, /etc and /var"
                    ));
                }
                continue;
            }
            if path == MODE {
                distro.mode = text(path, contents)?.trim().to_owned();
            } else if path == KEY {
                distro.key = Some(parse_key(&text(path, contents)?)?);
            } else if path == SIGNATURE {
                distro.signature = Some(text(path, contents)?);
            } else if path == IMAGE {
                let image = text(path, contents)?.trim().to_owned();
                if !recipe::is_image(&image) {
                    return Err(format!("/{IMAGE} has {image:?}, which isn't an image"));
                }
                distro.image = Some(image);
            } else if path == SERVICES {
                let contents = contents.ok_or_else(|| format!("/{path} can't be a directory"))?;
                distro.boot.push((SERVICES_NAME.into(), contents));
            } else if let Some(name) = inside(path, BOOT) {
                if name == SERVICES_NAME {
                    return Err(format!("the service list belongs in /{SERVICES}"));
                }
                let contents = contents.ok_or_else(|| format!("/{path} can't be a directory"))?;
                if !FIRST.contains(&name) {
                    distro.boot.push((name.into(), contents));
                }
            } else if path == HIDDEN || inside(path, HIDDEN).is_some() {
            } else if let Some(name) = inside(path, "usr") {
                distro.usr.push(Entry {
                    path: name.into(),
                    contents,
                });
            } else if path != "usr" {
                distro.rest.push(Entry {
                    path: path.clone(),
                    contents,
                });
            }
        }
        Ok(distro)
    }

    /// What it calls itself, for the boot menu.
    pub fn name(&self) -> String {
        let release = self.usr.iter().find(|entry| entry.path == "lib/os-release");
        let text = release.and_then(|entry| str::from_utf8(entry.contents.as_ref()?.bytes()?).ok());
        // The last one counts, as in a shell script.
        let mut lines = text.unwrap_or_default().lines().rev();
        let name = lines.find_map(|line| line.strip_prefix("PRETTY_NAME="));
        let name = name.unwrap_or("Minux").trim_matches(['"', '\'']);
        // The others mean something in the menu.
        let fits = |c: char| menu::is_title(c.encode_utf8(&mut [0; 4])) || c == ' ';
        let fits = |c: &char| fits(*c) && *c != ':';
        name.chars().filter(fits).take(60).collect()
    }
}

/// What a small file says.
fn text<C: Contents>(path: &str, contents: Option<C>) -> Result<String> {
    let bytes = contents.as_ref().and_then(Contents::bytes);
    let text = bytes.and_then(|bytes| str::from_utf8(bytes).ok());
    Ok(text
        .ok_or_else(|| format!("/{path} isn't text"))?
        .to_string())
}

/// All files of a version in the order that counts for its hash. The first one is the kernel.
/// `archive` has `/etc` and `/var`, and `list` says what is in `/usr`.
pub fn version_files<C>(
    mut boot: Vec<(String, C)>,
    archive: C,
    list: C,
    key: Option<C>,
    image: Option<C>,
) -> Vec<(String, C)> {
    let after = FIRST.len();
    boot.insert(after, (system_core::LIST.to_owned(), list));
    boot.insert(after, (system_core::FILES.to_owned(), archive));
    for (name, contents) in [(system_core::KEY, key), (system_core::IMAGE, image)] {
        boot.extend(contents.map(|contents| (name.to_owned(), contents)));
    }
    boot
}

/// The list of files whose hashes are known already.
pub fn usr_list<'a, C>(
    entries: &'a [Entry<C>],
    file: impl Fn(&'a C) -> store::File,
) -> Result<String> {
    let mut list = store::list::START.to_owned();
    for Entry { path, contents } in entries {
        if path.contains('\n') {
            return Err(format!("the list can't have a file called {path:?}"));
        }
        list += &match contents {
            None => format!("directory {path}\n"),
            Some(contents) => {
                let store::File { hash, size } = file(contents);
                format!("file {} {size} {path}\n", system_core::Hex(&hash))
            }
        };
    }
    Ok(list)
}

fn inside<'a>(path: &'a str, directory: &str) -> Option<&'a str> {
    path.strip_prefix(directory)?.strip_prefix('/')
}

/// The contents of a file, or nothing if it's a directory or missing. Minux has no links,
/// so a link to a file becomes a copy, which takes no more space.
fn read<C: Contents>(tree: &Tree<C>, path: &str) -> Result<Option<C>> {
    let mut place = path.to_owned();
    for _ in 0..8 {
        match tree.get(&place) {
            Some(Node::File(contents)) => return Ok(Some(contents.clone())),
            Some(Node::Link(to)) => {
                let mut parts: Vec<_> = match to.starts_with('/') {
                    true => Vec::new(),
                    false => place.split('/').collect(),
                };
                // The link's own name.
                parts.pop();
                for part in to.split('/') {
                    match part {
                        "" | "." => {}
                        ".." => drop(parts.pop()),
                        part => parts.push(part),
                    }
                }
                place = parts.join("/");
            }
            _ if place == path => return Ok(None),
            _ => break,
        }
    }
    Err(format!(
        "/{path} is a link, but not to a file, and Minux has no links"
    ))
}
