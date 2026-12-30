//! Puts `/var` on a disk.
//!
//! The first time, it gets a copy of what the image has there. After that, what is on
//! the disk counts, and only directories that are missing come from the image. So an
//! update of the system can add some, and nothing that someone removed comes back
//! except for those. Before that, homes from an older version move, and what programs saved in
//! them, see [`crate::homes`].

use crate::{
    content::{MAX_SIZE, Memory},
    homes::{move_all_programs, move_homes, move_programs},
    settings::HOME,
    tree::{TOP, Tree},
};
use ext2::{Disk, Ext2, Problem, ROOT, Type};
use files_protocol::{HOMES, MAX_NAME};

/// Why something is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeftOut {
    /// Links and devices, for example, and further names of the same file.
    Unsupported,
    /// There are more files than the service can have. Nothing after this is there.
    TooMany,
    Damaged,
    /// There was no room on the disk for something from the image.
    Full,
    /// The disk has a file in place of a directory from the image, or the other way
    /// around.
    InTheWay,
}

/// How much to copy at once.
const CHUNK: usize = 64 * 1024;

/// Replaces what is in the tree's `/var`, which must be as the image has it. If this
/// fails, it stays that way. Tells `report` what was left out, by its last name.
pub fn mount<'a, M: Memory, D: Disk>(
    tree: &mut Tree<'a, M, D>,
    mut disk: Ext2<'a, D>,
    mut report: impl FnMut(&[u8], LeftOut),
) -> Result<(), Problem> {
    let var = tree.child(TOP, b"var").expect("every tree has it");
    tree.node_mut(var).inode = ROOT;
    let moved = move_homes(&mut disk, &mut report);
    let moved = moved.and_then(|()| move_all_programs(&mut disk, &mut report));
    let copied = moved.and_then(|()| copy_image(tree, &mut disk, &mut report));
    if let Err(problem) = copied {
        for i in 0..tree.count() {
            tree.node_mut(i).inode = 0;
        }
        return Err(problem);
    }
    let root = disk.inode(ROOT)?;
    let node = tree.node_mut(var);
    node.set_mode(root.permissions());
    node.set_old_date(root.modified());
    tree.clear(var);
    tree.disk = Some(disk);
    tree.node_mut(var).pending = true;
    read_directories(tree, &mut report);
    tree.count_owned();
    Ok(())
}

/// Has the home of one user on a disk of its own, at the usual place. Nothing else is on
/// that disk, and nobody can add anything beside it. Use this on a new tree.
pub fn mount_home<'a, M: Memory, D: Disk>(
    tree: &mut Tree<'a, M, D>,
    name: &[u8],
    mut disk: Ext2<'a, D>,
    mut report: impl FnMut(&[u8], LeftOut),
) -> Result<(), Problem> {
    let root = disk.inode(ROOT)?;
    move_programs(&mut disk, ROOT, &mut report);
    let mut at = TOP;
    for part in HOMES.as_bytes().split(|byte| *byte == b'/').skip(1) {
        at = match tree.child(at, part) {
            Some(there) => there,
            None => tree.add_directory(at, part).map_err(|_| Problem::Full)?,
        };
    }
    let home = tree.add_directory(at, name).map_err(|_| Problem::Full)?;
    while at != TOP {
        tree.fix(at);
        at = tree.node(at).parent();
    }
    tree.disk = Some(disk);
    let node = tree.node_mut(home);
    node.inode = ROOT;
    node.set_mode(root.permissions());
    node.set_old_date(root.modified());
    node.pending = true;
    read_directories(tree, &mut report);
    tree.count_owned();
    Ok(())
}

/// Adds what is in those directories on the disk that are `pending`, and all below them.
/// Stops when there is no room for more.
pub(crate) fn read_directories<M: Memory, D: Disk>(
    tree: &mut Tree<M, D>,
    report: &mut impl FnMut(&[u8], LeftOut),
) {
    // New directories can be before the last one in the table.
    while let Some(i) = (0..tree.count()).find(|i| tree.node(*i).pending) {
        for i in i..tree.count() {
            if core::mem::take(&mut tree.node_mut(i).pending) && !read_directory(tree, i, report) {
                return;
            }
        }
    }
}

/// Copies what the disk should have from the image. Everything that it has then gets
/// an inode.
fn copy_image<M: Memory, D: Disk>(
    tree: &mut Tree<M, D>,
    disk: &mut Ext2<D>,
    report: &mut impl FnMut(&[u8], LeftOut),
) -> Result<(), Problem> {
    let is_new = is_new(disk)?;
    let image = tree.image();
    // Directories are always before what is in them, since nothing was removed yet.
    for i in 0..tree.count() {
        let node = *tree.node(i);
        let parent = tree.node(node.parent()).inode;
        if node.number() == 0 || parent == 0 {
            continue;
        }
        let name = node.name();
        let is_directory = node.is_directory();
        let made = match disk.find(parent, name)? {
            Some(found) => {
                let kind = disk.inode(found)?.kind();
                if (kind == Type::Directory) != is_directory {
                    report(name, LeftOut::InTheWay);
                    continue;
                }
                Ok(found)
            }
            None if is_directory || is_new => disk.create(parent, name, is_directory, 0),
            None => continue,
        };
        let copied = made.and_then(|inode| {
            if !is_directory && is_new {
                copy_file(disk, inode, &image[node.image_range()])?;
            }
            Ok(inode)
        });
        match copied {
            Ok(inode) => tree.node_mut(i).inode = inode,
            Err(Problem::Full) => report(name, LeftOut::Full),
            Err(problem) => return Err(problem),
        }
    }
    Ok(())
}

/// Whether there is nothing on the disk but the directory that every new one has.
fn is_new<D: Disk>(disk: &mut Ext2<D>) -> Result<bool, Problem> {
    let (mut place, mut name) = (0, [0; MAX_NAME]);
    while let Some((_, length)) = disk.next_entry(ROOT, &mut place, &mut name)? {
        if name[..length] != *b"lost+found" {
            return Ok(false);
        }
    }
    Ok(true)
}

fn copy_file<D: Disk>(disk: &mut Ext2<D>, inode: u32, contents: &[u8]) -> Result<(), Problem> {
    for (i, chunk) in contents.chunks(CHUNK).enumerate() {
        let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&chunk[at..][..to.len()]);
        let done = disk.write(inode, (i * CHUNK) as u64, chunk.len(), 0, copy)?;
        if done < chunk.len() {
            return Err(Problem::Full);
        }
    }
    Ok(())
}

/// Adds what is in a directory on the disk. Returns whether there is room for more.
fn read_directory<M: Memory, D: Disk>(
    tree: &mut Tree<M, D>,
    directory: u32,
    report: &mut impl FnMut(&[u8], LeftOut),
) -> bool {
    let number = tree.node(directory).inode;
    // What programs shouldn't see at the top of the disk: the changes to `/etc`, or in a home
    // the directory that `e2fsck` needs.
    let hidden = match tree.node(directory).parent() {
        TOP => HOME,
        _ => b"lost+found",
    };
    let (mut place, mut name) = (0, [0; MAX_NAME]);
    loop {
        let disk = tree.disk.as_mut().expect("it was just mounted");
        let (inode, length) = match disk.next_entry(number, &mut place, &mut name) {
            Ok(Some(found)) => found,
            Ok(None) => return true,
            Err(_) => {
                let itself = *tree.node(directory);
                report(itself.name(), LeftOut::Damaged);
                return true;
            }
        };
        let name = &name[..length];
        if number == ROOT && name == hidden {
            continue;
        }
        let found = match disk.inode(inode) {
            Ok(found) if found.links() > 0 && found.size() <= MAX_SIZE => found,
            _ => {
                report(name, LeftOut::Damaged);
                continue;
            }
        };
        if name.is_empty() || name.iter().any(|b| matches!(b, 0 | b'/')) {
            report(name, LeftOut::Damaged);
            continue;
        }
        let is_directory = found.kind() == Type::Directory;
        if found.kind() == Type::Other || !found.is_supported() {
            report(name, LeftOut::Unsupported);
            continue;
        }
        // A directory can only be in two places on a damaged disk. That could go on
        // forever.
        let may_be_twice = is_directory || found.links() > 1;
        if may_be_twice && (0..tree.count()).any(|i| tree.node(i).inode == inode) {
            // Settings have no further names on purpose. The computer stopped while this
            // moved, so it stays where it was.
            if tree.node(directory).keeps_changes && !is_directory {
                if tree.disk().remove(number, name, 0).is_err() {
                    report(name, LeftOut::Damaged);
                }
                continue;
            }
            let why = match is_directory {
                true => LeftOut::Damaged,
                false => LeftOut::Unsupported,
            };
            report(name, why);
            continue;
        }
        // Only settings are also in the image.
        let default = tree.child(directory, name);
        let default = default.filter(|_| tree.node(directory).keeps_changes);
        if let Some(i) = default {
            if tree.node(i).inode != 0 {
                report(name, LeftOut::Damaged);
                continue;
            }
            if tree.node(i).is_directory() == is_directory {
                let node = tree.node_mut(i);
                node.put_on_disk(inode, found.size());
                node.set_mode(found.permissions());
                node.set_old_date(found.modified());
                node.pending = is_directory;
                continue;
            }
            tree.hide(i);
        }
        let Ok(new) = tree.make(directory, name, is_directory, 0) else {
            report(name, LeftOut::TooMany);
            return false;
        };
        let node = tree.node_mut(new);
        node.inode = inode;
        node.set_mode(found.permissions());
        node.set_old_date(found.modified());
        node.has_default = default.is_some();
        node.pending = is_directory;
        if !is_directory {
            node.set_size(found.size());
        }
    }
}
