//! Container images. An image is a stack of layers. Each is a tar archive with the files that
//! it adds, and empty files with special names for those that it removes. See the
//! [specification](https://github.com/opencontainers/image-spec/blob/main/layer.md).

use alloc::{
    borrow::ToOwned,
    collections::BTreeMap,
    format,
    string::{String, ToString},
    vec::Vec,
};

/// `C` stands for the contents of a file, which may be somewhere else.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node<C> {
    Directory,
    File(C),
    /// Where a symbolic link leads.
    Link(String),
}

/// All files of an image, by their paths without a slash at the start. A directory always
/// comes before what is in it.
pub type Tree<C> = BTreeMap<String, Node<C>>;

/// In front of the name of a file that a layer removes.
const REMOVED: &str = ".wh.";
/// A layer with this in a directory removes everything that was in there.
const ALL_REMOVED: &str = ".wh..wh..opq";

/// Puts layers on top of each other.
pub struct Stack<C> {
    /// With the number of the layer that something is from. What a layer removes was always in
    /// one before, never in itself, also if it comes after files with the same names.
    tree: BTreeMap<String, (usize, Node<C>)>,
    layer: usize,
}

impl<C> Default for Stack<C> {
    fn default() -> Self {
        Self {
            tree: BTreeMap::new(),
            layer: 0,
        }
    }
}

impl<C: Clone> Stack<C> {
    /// What comes from now on is in another layer.
    pub fn next_layer(&mut self) {
        self.layer += 1;
    }

    /// Removes something if that's what this file is for, and otherwise returns false. The
    /// path must be [`clean`].
    pub fn remove(&mut self, path: &str) -> bool {
        let (directory, name) = path.rsplit_once('/').unwrap_or(("", path));
        if name == ALL_REMOVED {
            self.remove_inside(directory);
        } else if let Some(name) = name.strip_prefix(REMOVED) {
            let path = match directory {
                "" => name.to_owned(),
                _ => format!("{directory}/{name}"),
            };
            self.remove_inside(&path);
            if self.is_older(&path) {
                self.tree.remove(&path);
            }
        } else {
            return false;
        }
        true
    }

    fn is_older(&self, path: &str) -> bool {
        self.tree
            .get(path)
            .is_some_and(|(layer, _)| *layer < self.layer)
    }

    /// Only what is from the layers before.
    fn remove_inside(&mut self, directory: &str) {
        let start = match directory {
            "" => String::new(),
            _ => format!("{directory}/"),
        };
        let inside = self.tree.range(start.clone()..);
        let inside = inside.take_while(|(path, _)| path.starts_with(&start));
        let old = inside.filter(|(_, (layer, _))| *layer < self.layer);
        let old: Vec<_> = old.map(|(path, _)| path.clone()).collect();
        for path in old {
            self.tree.remove(&path);
        }
    }

    /// Adds something, also in place of what was there. The path must be [`clean`].
    pub fn add(&mut self, path: &str, node: Node<C>) -> Result<(), String> {
        if path.is_empty() {
            return Ok(());
        }
        // Some tools leave them out.
        for (i, _) in path.match_indices('/') {
            let parent = self.tree.entry(path[..i].to_owned());
            let (layer, parent) = parent.or_insert((self.layer, Node::Directory));
            if !matches!(parent, Node::Directory) {
                return Err(format!("{path} is in something that isn't a directory"));
            }
            *layer = self.layer;
        }
        if !matches!(node, Node::Directory) {
            let start = format!("{path}/");
            let mut inside = self.tree.range(start.clone()..);
            if inside
                .next()
                .is_some_and(|(path, _)| path.starts_with(&start))
            {
                self.remove_inside(path);
            }
        }
        self.tree.insert(path.to_owned(), (self.layer, node));
        Ok(())
    }

    /// Adds another name for a file that was there before.
    pub fn add_name(&mut self, path: &str, other: &str) -> Result<(), String> {
        let node = self.tree.get(other);
        let (_, node) = node.ok_or_else(|| format!("{path} is a link to nothing"))?;
        self.add(path, node.clone())
    }

    pub fn finish(self) -> Tree<C> {
        let all = self.tree.into_iter();
        all.map(|(path, (_, node))| (path, node)).collect()
    }
}

/// A path without what makes no difference.
pub fn clean(path: &[u8]) -> Result<String, String> {
    let path = str::from_utf8(path).map_err(|_| "a file's name isn't UTF-8".to_string())?;
    let parts = path.split('/').filter(|part| !matches!(*part, "" | "."));
    let parts: Vec<_> = parts.collect();
    if parts.contains(&"..") {
        return Err(format!("{path:?} leads out of the image"));
    }
    Ok(parts.join("/"))
}
