//! Distros: systems that others make from the Minux base image, with ordinary tools for
//! container images.
//!
//! An image has `/usr`, `/etc` with the default settings, and `/var` for an empty disk.
//! What the bootloader needs is in there too, in [`BOOT`], and [`MODE`] says what Minux
//! starts. Neither shows up when it runs.

use crate::{
    Result,
    disk::Entry,
    keys,
    oci::{Node, Tree},
};

/// The kernel and the files that the bootloader loads with it.
const BOOT: &str = "usr/lib/minux/boot";
/// One of the modes of `cargo xtask run`.
const MODE: &str = "usr/lib/minux/mode";
/// The public key for its versions, if they are signed.
const KEY: &str = "usr/lib/minux/key";
/// Its own list of services, instead of the desktop's.
const SERVICES: &str = "usr/lib/minux/services";
/// The desktop's list, for distros to start from. Nothing reads it.
const DEFAULT_SERVICES: &str = "usr/lib/minux/services.default";
const HIDDEN: &str = "usr/lib/minux";

/// The kernel and those that init expects first, in this order.
const FIRST: [&str; 3] = ["kernel", "init", "tests"];

/// Some tools leave things there while they build.
const IGNORED: [&str; 5] = ["dev", "proc", "run", "sys", "tmp"];

pub struct Distro {
    pub mode: String,
    pub key: Option<signed::Key>,
    /// Starts with [`FIRST`].
    pub boot: Vec<(String, Vec<u8>)>,
    /// Paths go from `/usr`.
    pub usr: Vec<Entry>,
    /// `/etc` and `/var`. Paths go from the top.
    pub rest: Vec<Entry>,
}

impl Distro {
    pub fn into_tree(self) -> Tree {
        let mut tree = Tree::new();
        for path in ["usr", "usr/lib", HIDDEN, BOOT] {
            tree.insert(path.into(), Node::Directory);
        }
        tree.insert(MODE.into(), Node::File(format!("{}\n", self.mode).into()));
        if let Some(key) = self.key {
            let key = format!("{}\n", signed::to_hex(&key));
            tree.insert(KEY.into(), Node::File(key.into()));
        }
        let list = include_bytes!("../../user/init/weston.services");
        tree.insert(DEFAULT_SERVICES.into(), Node::File(list.into()));
        for (name, contents) in self.boot {
            let path = match &*name {
                crate::SERVICES => SERVICES.into(),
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

    pub fn from_tree(tree: &Tree) -> Result<Self> {
        let mut distro = Self {
            mode: String::new(),
            key: None,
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
                    )
                    .into());
                }
                continue;
            }
            if path == MODE {
                let mode = contents.unwrap_or_default();
                distro.mode = str::from_utf8(&mode)?.trim().to_owned();
            } else if path == KEY {
                let text = contents.unwrap_or_default();
                distro.key = Some(keys::parse_public(str::from_utf8(&text)?)?);
            } else if path == SERVICES {
                let contents = contents.ok_or(format!("/{path} can't be a directory"))?;
                distro.boot.push((crate::SERVICES.into(), contents));
            } else if let Some(name) = inside(path, BOOT) {
                if name == crate::SERVICES {
                    return Err(format!("the service list belongs in /{SERVICES}").into());
                }
                let contents = contents.ok_or(format!("/{path} can't be a directory"))?;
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
        distro.check_services()?;
        Ok(distro)
    }

    /// Finds mistakes now that would otherwise leave people with only a shell.
    fn check_services(&self) -> Result<()> {
        let find = |name: &str| self.boot.iter().find(|(other, _)| other == name);
        let Some((_, list)) = find(crate::SERVICES) else {
            return Ok(());
        };
        if self.mode != "weston" {
            let mode = &self.mode;
            return Err(format!("/{SERVICES} only works if /{MODE} is weston, not {mode}").into());
        }
        let mut storage = service_list::Storage::new();
        let list = str::from_utf8(list)?;
        let services = service_list::parse(list, &mut storage)
            .map_err(|problem| format!("/{SERVICES} has a mistake in {problem}"))?;
        let has = |name: &str| find(name).is_some();
        match services.iter().find(|service| !service.has_program(has)) {
            None => Ok(()),
            Some(service) => {
                let (name, program) = (service.name, service.loaded.unwrap_or_default());
                Err(format!("/{SERVICES}: {name} needs {program}, which isn't in /{BOOT}").into())
            }
        }
    }

    /// What it calls itself, for the boot menu.
    pub fn name(&self) -> String {
        let release = self.usr.iter().find(|entry| entry.path == "lib/os-release");
        let text = release.and_then(|entry| str::from_utf8(entry.contents.as_deref()?).ok());
        // The last one counts, as in a shell script.
        let mut lines = text.unwrap_or_default().lines().rev();
        let name = lines.find_map(|line| line.strip_prefix("PRETTY_NAME="));
        let name = name.unwrap_or("Minux").trim_matches(['"', '\'']);
        // The others mean something in the menu.
        let fits = |c: char| c.is_alphanumeric() || " .-_+()".contains(c);
        name.chars().filter(|c| fits(*c)).take(60).collect()
    }
}

fn inside<'a>(path: &'a str, directory: &str) -> Option<&'a str> {
    path.strip_prefix(directory)?.strip_prefix('/')
}

/// The contents of a file, or nothing if it's a directory or missing. Minux has no links,
/// so a link to a file becomes a copy, which takes no more space.
fn read(tree: &Tree, path: &str) -> Result<Option<Vec<u8>>> {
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
    Err(format!("/{path} is a link, but not to a file, and Minux has no links").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> Tree {
        let text = |text: &str| Some(text.as_bytes().to_vec());
        let entry = |path: &str, contents| Entry {
            path: path.into(),
            contents,
        };
        let boot = ["kernel", "init", "tests", "a", "a.needs"];
        Distro {
            mode: "weston".into(),
            key: Some([3; 32]),
            boot: boot.map(|name| (name.into(), name.into())).into(),
            usr: vec![
                entry("bin", None),
                entry("bin/a", text("a")),
                entry(
                    "lib/os-release",
                    text("PRETTY_NAME=Minux\nPRETTY_NAME=\"Top/hat 1\"\n"),
                ),
            ],
            rest: vec![entry("etc/hostname", text("x"))],
        }
        .into_tree()
    }

    #[test]
    fn survives_the_way_through_an_image() {
        let distro = Distro::from_tree(&base()).unwrap();
        assert_eq!(distro.mode, "weston");
        assert_eq!(distro.name(), "Tophat 1");
        let boot: Vec<_> = distro.boot.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(boot, ["kernel", "init", "tests", "a", "a.needs"]);
        let usr: Vec<_> = distro.usr.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(usr, ["bin", "bin/a", "lib", "lib/os-release"]);
        let rest: Vec<_> = distro
            .rest
            .iter()
            .map(|entry| entry.path.as_str())
            .collect();
        assert_eq!(rest, ["etc", "etc/hostname"]);
        assert_eq!(distro.into_tree(), base());
    }

    #[test]
    fn refuses_private_keys() {
        let mut tree = base();
        let private = keys::private_text(&[1; 32]);
        tree.insert(KEY.into(), Node::File(private.into()));
        let error = Distro::from_tree(&tree).err().unwrap().to_string();
        assert!(error.contains("private"), "{error}");
    }

    #[test]
    fn brings_its_own_services() {
        let with = |path: &str, text: &str| {
            let mut tree = base();
            tree.insert(path.into(), Node::File(text.into()));
            Distro::from_tree(&tree)
        };
        let list = "service names\nprogram names\nframes 64\nkeep answering\n\
            service x\nprogram a\nframes 9\nkeep once\n";
        let distro = with(SERVICES, list).unwrap();
        assert_eq!(distro.boot.last().unwrap().0, "services");
        let tree = distro.into_tree();
        assert!(tree.get(SERVICES) == Some(&Node::File(list.into())));

        let error = |list: &str| with(SERVICES, list).err().unwrap().to_string();
        assert!(error(&list.replace("keep once", "keep twice")).contains("line 8"));
        assert!(error(&list.replace("program a", "program b")).contains("x needs b"));
        assert!(with("usr/lib/minux/boot/services", list).is_err());
        let mut console = tree.clone();
        console.insert(MODE.into(), Node::File("console".into()));
        assert!(Distro::from_tree(&console).is_err());
        // Nothing reads the one to start from.
        assert!(with(DEFAULT_SERVICES, "nonsense").is_ok());
    }

    #[test]
    fn copies_links() {
        let mut tree = base();
        tree.insert("usr/bin/b".into(), Node::Link("../bin/./a".into()));
        tree.insert("usr/bin/c".into(), Node::Link("/usr/bin/b".into()));
        let distro = Distro::from_tree(&tree).unwrap();
        let c = distro
            .usr
            .iter()
            .find(|entry| entry.path == "bin/c")
            .unwrap();
        assert_eq!(c.contents.as_deref(), Some(&b"a"[..]));
        for bad in ["/usr/bin", "nowhere", "d"] {
            tree.insert("usr/bin/d".into(), Node::Link(bad.into()));
            assert!(Distro::from_tree(&tree).is_err());
        }
    }

    #[test]
    fn has_only_three_directories() {
        let mut tree = base();
        tree.insert("tmp".into(), Node::Directory);
        tree.insert("tmp/left".into(), Node::File(Vec::new()));
        tree.insert("home".into(), Node::Directory);
        assert!(Distro::from_tree(&tree).is_ok());
        tree.insert("home/me".into(), Node::File(Vec::new()));
        assert!(Distro::from_tree(&tree).is_err());
        assert!(Distro::from_tree(&Tree::new()).is_err());
    }
}
