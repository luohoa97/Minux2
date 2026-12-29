//! Keeps changes to `/etc` on the disk.
//!
//! The image has the defaults, and an update can bring new ones. Only what someone
//! changed is on the disk, and hides the default with the same name. It's in a
//! directory there that isn't visible in `/var`:
//!
//! - `changed/` has whole files and directories, at the same paths as in `/etc`.
//! - `removed` is a list of defaults that were removed, one path on each line. That
//!   hides everything below them too.
//!
//! What is in `changed/` counts even if the path is in `removed`. So everything here
//! can happen in two steps, and stopping between them does no harm.

use crate::{
    content::Memory,
    mount::{LeftOut, read_directories},
    tree::{TOP, Tree, failure},
};
use ext2::{Disk, Problem, ROOT, Type};
use files_protocol::{Failure, MAX_PATH};

/// What the directory on the disk is called.
pub(crate) const HOME: &[u8] = b".etc";
const CHANGED: &[u8] = b"changed";
const REMOVED: &[u8] = b"removed";
/// A file that isn't complete yet.
const NEW: &[u8] = b"new";

/// How much to copy at once.
const CHUNK: usize = 64 * 1024;

/// Applies the changes on the tree's disk, and keeps new ones there. `/etc` must be as
/// the image has it. If this fails, it stays that way, and changes stay in memory.
pub fn mount<M: Memory, D: Disk>(
    tree: &mut Tree<M, D>,
    mut report: impl FnMut(&[u8], LeftOut),
) -> Result<(), Problem> {
    let etc = tree.child(TOP, b"etc").expect("every tree has it");
    let home = need(tree.disk(), ROOT, HOME)?;
    let changed = need(tree.disk(), home, CHANGED)?;
    hide_removed(tree, etc, home, &mut report)?;

    for i in 0..tree.count() {
        let mut above = i;
        while above != TOP && above != etc {
            above = tree.node(above).parent();
        }
        if above == etc && tree.node(i).number() != 0 {
            let node = tree.node_mut(i);
            (node.keeps_changes, node.has_default) = (true, true);
        }
    }
    tree.settings = home;
    let mode = tree.disk().inode(changed)?.permissions();
    let node = tree.node_mut(etc);
    node.set_mode(mode);
    node.put_on_disk(changed, 0);
    node.pending = true;
    read_directories(tree, &mut report);
    Ok(())
}

/// Finds a directory on the disk, or makes it.
fn need<D: Disk>(disk: &mut ext2::Ext2<D>, parent: u32, name: &[u8]) -> Result<u32, Problem> {
    match disk.find(parent, name)? {
        Some(found) if disk.inode(found)?.kind() == Type::Directory => Ok(found),
        Some(_) => Err(Problem::Damaged),
        None => disk.create(parent, name, true, 0),
    }
}

fn hide_removed<M: Memory, D: Disk>(
    tree: &mut Tree<M, D>,
    etc: u32,
    home: u32,
    report: &mut impl FnMut(&[u8], LeftOut),
) -> Result<(), Problem> {
    let Some(list) = tree.disk().find(home, REMOVED)? else {
        return Ok(());
    };
    let mut at = 0;
    loop {
        let mut line = [0; MAX_PATH + 1];
        let copy = |at: usize, from: &[u8]| line[at..][..from.len()].copy_from_slice(from);
        let length = tree.disk().read(list, at, MAX_PATH + 1, copy)?;
        if length == 0 {
            return Ok(());
        }
        let Some(end) = line[..length].iter().position(|b| *b == b'\n') else {
            report(REMOVED, LeftOut::Damaged);
            return Ok(());
        };
        at += end as u64 + 1;
        // This version may not have it at all.
        if let Ok(found) = tree.walk(etc, &line[..end])
            && found != etc
        {
            tree.hide(found);
        }
    }
}

impl<M: Memory, D: Disk> Tree<'_, M, D> {
    /// Makes sure that a directory with settings is on the disk, before something in it
    /// changes. Others stay as they are.
    pub(crate) fn need_directory(&mut self, directory: u32) -> Result<(), Failure> {
        while self.node(directory).keeps_changes && self.node(directory).inode == 0 {
            let mut first = directory;
            while self.node(self.node(first).parent()).inode == 0 {
                first = self.node(first).parent();
            }
            let node = *self.node(first);
            let parent = self.node(node.parent()).inode;
            let made = need(self.disk(), parent, node.name()).map_err(failure)?;
            self.node_mut(first).put_on_disk(made, 0);
        }
        Ok(())
    }

    /// Puts the first `keep` bytes of a default on the disk, so that it can change.
    pub(crate) fn copy_to_disk(&mut self, i: u32, keep: u64) -> Result<(), Failure> {
        let node = *self.node(i);
        self.need_directory(node.parent())?;
        let parent = self.node(node.parent()).inode;
        self.check_unused(parent, node.name())?;
        let old = &self.image()[node.image_range()];
        let old = &old[..old.len().min(usize::try_from(keep).unwrap_or(usize::MAX))];
        let home = self.settings;
        self.remove_new().map_err(failure)?;
        let disk = self.disk();
        let inode = disk.create(home, NEW, false, 0).map_err(failure)?;
        for (i, chunk) in old.chunks(CHUNK).enumerate() {
            let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&chunk[at..][..to.len()]);
            let done = disk.write(inode, (i * CHUNK) as u64, chunk.len(), 0, copy);
            let done = done.map_err(failure);
            if done != Ok(chunk.len()) {
                // The next one tries this again.
                let _ = self.remove_new();
                return Err(done.err().unwrap_or(Failure::NoSpace));
            }
        }
        // It only counts once it's complete.
        disk.rename((home, NEW), (parent, node.name()), 0)
            .map_err(failure)?;
        self.node_mut(i).put_on_disk(inode, old.len() as u64);
        Ok(())
    }

    /// Removes what is left if the computer stopped while it copied a file.
    fn remove_new(&mut self) -> Result<(), Problem> {
        let home = self.settings;
        let disk = self.disk();
        if disk.find(home, NEW)?.is_some() {
            let inode = disk.remove(home, NEW, 0)?;
            disk.free(inode, 0)?;
        }
        Ok(())
    }

    /// Makes sure that a default doesn't come back after a restart. What is on the disk
    /// with that name still counts.
    pub(crate) fn forget_default(&mut self, i: u32) -> Result<(), Failure> {
        if !self.node(i).has_default {
            return Ok(());
        }
        // From the end to the start.
        let mut line = [0; MAX_PATH + 1];
        let mut start = line.len();
        let mut here = i;
        while self.node(self.node(here).parent()).keeps_changes {
            let node = self.node(here);
            let name = node.name();
            // The list couldn't have it.
            if name.contains(&b'\n') {
                return Err(Failure::NotAllowed);
            }
            let end = start;
            start = end
                .checked_sub(name.len() + 1)
                .ok_or(Failure::NameTooLong)?;
            line[start..end - 1].copy_from_slice(name);
            line[end - 1] = match here == i {
                true => b'\n',
                false => b'/',
            };
            here = node.parent();
        }
        let line = &line[start..];

        let home = self.settings;
        let disk = self.disk();
        let list = match disk.find(home, REMOVED).map_err(failure)? {
            Some(list) => list,
            None => disk.create(home, REMOVED, false, 0).map_err(failure)?,
        };
        let size = disk.inode(list).map_err(failure)?.size();
        let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&line[at..][..to.len()]);
        let done = disk.write(list, size, line.len(), 0, copy);
        if done.map_err(failure)? < line.len() {
            disk.resize(list, size, 0).map_err(failure)?;
            return Err(Failure::NoSpace);
        }
        self.node_mut(i).has_default = false;
        Ok(())
    }
}
