//! Finds mistakes in distros that others make, before anyone starts them. What a distro is
//! says `user/system/core/src/distro.rs`, because Minux itself reads them, too.

use crate::{Result, oci::Tree};

pub type Distro = system_image::distro::Distro<Vec<u8>>;

/// The list of services that distros can start from.
pub const DEFAULT_SERVICES: &str = include_str!("../../user/init/weston.services");

pub fn from_tree(tree: &Tree) -> Result<Distro> {
    let distro = Distro::from_tree(tree)?;
    check_services(&distro)?;
    Ok(distro)
}

/// Finds mistakes now that would otherwise leave people with only a shell.
fn check_services(distro: &Distro) -> Result<()> {
    const PATH: &str = "/usr/lib/minux/services";
    let find = |name: &str| distro.boot.iter().find(|(other, _)| other == name);
    let Some((_, list)) = find(crate::SERVICES) else {
        return Ok(());
    };
    if distro.mode != "weston" {
        let mode = &distro.mode;
        let why = format!("{PATH} only works if /usr/lib/minux/mode is weston, not {mode}");
        return Err(why.into());
    }
    let mut storage = service_list::Storage::new();
    let list = str::from_utf8(list)?;
    let services = service_list::parse(list, &mut storage)
        .map_err(|problem| format!("{PATH} has a mistake in {problem}"))?;
    let in_usr = |name: &str| {
        let mut files = distro.usr.iter().filter(|entry| entry.contents.is_some());
        files.any(|entry| {
            entry.path.strip_prefix("bin/") == Some(name)
                || entry.path.strip_prefix("libexec/") == Some(name)
        })
    };
    let has = |name: &str| find(name).is_some() || in_usr(name);
    match services.iter().find(|service| !service.has_program(has)) {
        None => Ok(()),
        Some(service) => {
            let (name, program) = (service.name, service.loaded.unwrap_or_default());
            let why =
                format!("{PATH}: {name} needs {program}, which isn't in /usr/bin or /usr/libexec");
            Err(why.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::oci::Node;

    #[test]
    fn brings_its_own_services() {
        const SERVICES: &str = "usr/lib/minux/services";
        let mut base = Tree::new();
        for name in ["kernel", "init", "tests", "a", "a.needs"] {
            base.insert(
                format!("usr/lib/minux/boot/{name}"),
                Node::File(name.into()),
            );
        }
        base.insert("usr/lib/minux/mode".into(), Node::File("weston\n".into()));
        let with = |path: &str, text: &str| {
            let mut tree = base.clone();
            tree.insert(path.into(), Node::File(text.into()));
            from_tree(&tree)
        };
        let list = "service names\nprogram names\nframes 64\nkeep answering\n\
            service x\nprogram a\nframes 9\nkeep once\n";
        let distro = with(SERVICES, list).unwrap();
        assert_eq!(distro.boot.last().unwrap().0, "services");
        let tree = distro.into_tree(DEFAULT_SERVICES);
        assert!(tree.get(SERVICES) == Some(&Node::File(list.into())));

        let error = |list: &str| with(SERVICES, list).err().unwrap().to_string();
        assert!(error(&list.replace("keep once", "keep twice")).contains("line 8"));
        let other = list.replace("program a", "program b");
        assert!(error(&other).contains("x needs b"));
        for directory in ["bin", "libexec"] {
            let mut tree = base.clone();
            tree.insert(format!("usr/{directory}/b"), Node::File("b".into()));
            tree.insert(SERVICES.into(), Node::File(other.clone().into()));
            assert!(from_tree(&tree).is_ok());
        }
        let mut console = tree.clone();
        console.insert("usr/lib/minux/mode".into(), Node::File("console".into()));
        assert!(from_tree(&console).is_err());
    }
}
