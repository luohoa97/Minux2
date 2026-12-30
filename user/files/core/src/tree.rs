//! The tree of files and directories.
//!
//! At the top are only `/usr`, `/etc` and `/var`. Nobody can change what is in
//! `/usr`, or add to the top. Files from the image stay where the bootloader put
//! them until someone writes to them.
//!
//! What is in `/usr` can be in a [`store::Store`], which checks everything it reads.
//!
//! What is in `/var` can be on a disk. The tree then still knows every name, and only
//! reads contents from there. Each change goes to the disk first.
//!
//! What is in `/etc` comes from the image, and changes to it can be on the disk. See
//! [`crate::settings`].
//!
//! What downloaded programs keep in directories of their own is limited. See [`downloads`].

use crate::content::{Content, MAX_SIZE, Memory, PAGE, Pages};
use ext2::{Disk, Ext2, Problem};
use files_protocol::{Failure, HOMES, MAX_NAME, downloads, entry, node};
use store::{Store, list};

/// More than fit in a [`crate::server::Grant`] make no sense.
pub const MAX_NODES: usize = 32768;
const _: () = assert!(downloads::MAX_FILES <= ext2::INODES / 4);

/// How many bits the number of a node has.
pub const NUMBER_BITS: u32 = 43;

/// The top directory. As a link to another node, this number means that there is
/// none, because nothing contains the top.
pub const TOP: u32 = 0;
const NONE: u32 = 0;

/// The permission bits of what is new, as on the disk.
const DIRECTORY_MODE: u16 = 0o755;
const FILE_MODE: u16 = 0o644;

/// The directories at the top, and whether their contents are fixed.
const TOP_NAMES: [(&[u8], bool); 3] = [(b"usr", true), (b"etc", false), (b"var", false)];

/// A file or directory. A new table is all zeros, so that it takes no room in the
/// program file.
#[derive(Clone, Copy)]
pub struct Node {
    /// No other node ever has the same. 0 if this one is free.
    number: u64,
    /// Orders the entries of a directory. New ones come last.
    place: u64,
    /// In milliseconds since the start, or 0 if it hasn't changed since then.
    modified: u64,
    /// When it last changed before the start, in seconds since 1970, or 0 if nobody knows.
    old_date: u32,
    size: u64,
    /// The permission bits. They decide nothing.
    mode: u16,
    /// Where it starts in the image, if it's still in there, or where its hash is in
    /// the list of the store's files.
    image_start: usize,
    content: Content,
    parent: u32,
    next: u32,
    /// The first and the last entry of a directory.
    first: u32,
    last: u32,
    /// Its number on the disk, or 0 if it's in memory.
    pub(crate) inode: u32,
    /// How often it's open. A removed node stays until that's 0.
    opens: u32,
    is_directory: bool,
    in_image: bool,
    in_store: bool,
    /// Whether nobody may change it, or add to it.
    fixed: bool,
    removed: bool,
    /// Whether this only stands for its name in its parent, where a file may be or not. It
    /// counts as removed, and keeps its parent open.
    is_name: bool,
    /// Whether changes to this go to the disk while the rest stays in the image.
    pub(crate) keeps_changes: bool,
    /// Whether the image has something with this name, which would come back if this
    /// was only removed from the disk.
    pub(crate) has_default: bool,
    /// Only while the disk is being read: whether this has yet to be done.
    pub(crate) pending: bool,
    /// The directory of a downloaded program that this counts for, or [`NONE`]. Such a
    /// directory has itself here. A removed file still counts for it while it's open.
    owner: u32,
    /// How many files and directories count for this one, and how many bytes.
    owned_files: u32,
    owned_bytes: u64,
    name_length: u8,
    name: [u8; MAX_NAME],
}

impl Node {
    pub const FREE: Self = Self {
        number: 0,
        place: 0,
        modified: 0,
        old_date: 0,
        size: 0,
        mode: 0,
        image_start: 0,
        content: Content::EMPTY,
        parent: NONE,
        next: NONE,
        first: NONE,
        last: NONE,
        inode: 0,
        opens: 0,
        is_directory: false,
        in_image: false,
        in_store: false,
        fixed: false,
        removed: false,
        is_name: false,
        keeps_changes: false,
        has_default: false,
        pending: false,
        owner: NONE,
        owned_files: 0,
        owned_bytes: 0,
        name_length: 0,
        name: [0; MAX_NAME],
    };

    pub(crate) fn name(&self) -> &[u8] {
        &self.name[..usize::from(self.name_length)]
    }

    pub fn number(&self) -> u64 {
        self.number
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn modified(&self) -> u64 {
        self.modified
    }

    pub fn old_date(&self) -> u32 {
        self.old_date
    }

    pub(crate) fn set_old_date(&mut self, seconds: u32) {
        self.old_date = seconds;
    }

    pub fn mode(&self) -> u16 {
        self.mode
    }

    pub(crate) fn set_mode(&mut self, mode: u16) {
        self.mode = mode;
    }

    pub fn is_directory(&self) -> bool {
        self.is_directory
    }

    /// Whether it comes from the disk with `/usr`, so that it never changes.
    pub fn is_in_store(&self) -> bool {
        self.in_store
    }

    pub fn is_fixed(&self) -> bool {
        self.fixed
    }

    pub(crate) fn parent(&self) -> u32 {
        self.parent
    }

    pub(crate) fn set_size(&mut self, size: u64) {
        self.size = size;
    }

    /// Has the contents of a file, or some of what is in a directory, on the disk from
    /// now on.
    pub(crate) fn put_on_disk(&mut self, inode: u32, size: u64) {
        self.inode = inode;
        if !self.is_directory {
            (self.in_image, self.size) = (false, size);
        }
    }

    /// How many bytes this counts for. A directory has at least one block on the disk.
    fn charge(&self) -> u64 {
        match self.is_directory {
            true => PAGE as u64,
            false => self.size.next_multiple_of(PAGE as u64),
        }
    }

    /// Where a file from the image is in there.
    pub(crate) fn image_range(&self) -> core::ops::Range<usize> {
        self.image_start..self.image_start + self.size as usize
    }

    pub fn is_removed(&self) -> bool {
        self.removed
    }

    pub fn is_name(&self) -> bool {
        self.is_name
    }

    pub fn kind(&self) -> u64 {
        match self.is_directory {
            true => node::DIRECTORY,
            false => node::FILE,
        }
    }
}

/// Where the contents of a new file are.
#[derive(Clone, Copy)]
pub(crate) enum Contents {
    /// At a place in the image.
    Image { start: usize, size: usize },
    /// In the store, with the hash at a place in its list.
    Store { hash_at: usize, size: u64 },
}

pub struct Tree<'a, M, D> {
    nodes: &'a mut [Node],
    pages: Pages<M>,
    /// Has the nodes with an inode.
    pub(crate) disk: Option<Ext2<'a, D>>,
    /// The directory on the disk with changes to `/etc`, or 0 if they aren't there.
    pub(crate) settings: u32,
    image: &'a [u8],
    /// Has the files that are `in_store`, and the list of them.
    store: Option<(Store<'a, D>, &'a [u8])>,
    next_number: u64,
    /// Where to look for a free node first.
    look_at: usize,
}

impl<'a, M: Memory, D: Disk> Tree<'a, M, D> {
    /// Makes one with only the three directories. `nodes` must all be free, with
    /// room for at least those. Numbers of nodes count up from `first_number`.
    pub fn new(nodes: &'a mut [Node], memory: M, image: &'a [u8], first_number: u64) -> Self {
        assert!(nodes.len() > TOP_NAMES.len() && nodes.len() <= MAX_NODES);
        let mut tree = Self {
            nodes,
            pages: Pages::new(memory),
            disk: None,
            settings: 0,
            image,
            store: None,
            next_number: first_number.max(1),
            look_at: 0,
        };
        let number = tree.number();
        tree.nodes[TOP as usize] = Node {
            number,
            is_directory: true,
            mode: DIRECTORY_MODE,
            fixed: true,
            ..Node::FREE
        };
        for (name, fixed) in TOP_NAMES {
            let made = tree.make(TOP, name, true, 0);
            let made = made.expect("there is room for these");
            tree.nodes[made as usize].fixed = fixed;
        }
        tree
    }

    pub fn node(&self, i: u32) -> &Node {
        &self.nodes[i as usize]
    }

    pub(crate) fn node_mut(&mut self, i: u32) -> &mut Node {
        &mut self.nodes[i as usize]
    }

    /// Nobody can add anything to this directory from now on, or remove something.
    pub(crate) fn fix(&mut self, directory: u32) {
        self.node_mut(directory).fixed = true;
    }

    fn number(&mut self) -> u64 {
        let number = (self.next_number & ((1 << NUMBER_BITS) - 1)).max(1);
        self.next_number += 1;
        number
    }

    pub(crate) fn count(&self) -> u32 {
        self.nodes.len() as u32
    }

    /// How many more files and directories fit in the table.
    pub(crate) fn count_free(&self) -> u32 {
        self.nodes.iter().filter(|node| node.number == 0).count() as u32
    }

    pub(crate) fn disk(&mut self) -> &mut Ext2<'a, D> {
        self.disk.as_mut().expect("only a disk's nodes have inodes")
    }

    /// The node with a place in the table, if it still has that number.
    pub fn find(&self, i: u32, number: u64) -> Option<u32> {
        let node = self.nodes.get(i as usize)?;
        (number != 0 && node.number == number).then_some(i)
    }

    /// The entries of a directory, in order.
    fn entries(&self, directory: u32) -> impl Iterator<Item = u32> {
        let mut next = self.node(directory).first;
        core::iter::from_fn(move || {
            let this = next;
            next = self.node(this).next;
            (this != NONE).then_some(this)
        })
    }

    pub fn child(&self, directory: u32, name: &[u8]) -> Option<u32> {
        let mut entries = self.entries(directory);
        entries.find(|i| self.node(*i).name() == name)
    }

    /// Follows a path. It can't lead further up than where it starts.
    pub fn walk(&self, start: u32, path: &[u8]) -> Result<u32, Failure> {
        if path.is_empty() {
            return Ok(start);
        }
        if path[0] == b'/' {
            return Err(Failure::BadArgument);
        }
        let (mut here, mut depth) = (start, 0u32);
        for name in path.split(|b| *b == b'/') {
            if !self.node(here).is_directory {
                return Err(Failure::NotDirectory);
            }
            match name {
                b"" | b"." => {}
                b".." => {
                    depth = depth.checked_sub(1).ok_or(Failure::NotAllowed)?;
                    here = self.node(here).parent;
                }
                name if name.len() > MAX_NAME => return Err(Failure::NameTooLong),
                name => {
                    here = self.child(here, name).ok_or(Failure::NotFound)?;
                    depth += 1;
                }
            }
        }
        Ok(here)
    }

    /// Follows a path to the directory that its last part is in, or would be.
    pub fn walk_to_last<'p>(&self, start: u32, path: &'p [u8]) -> Result<Last<'p>, Failure> {
        let end = path.iter().rposition(|b| *b != b'/').map_or(0, |i| i + 1);
        let (whole, must_be_directory) = (&path[..end], end < path.len());
        if path.first().is_none_or(|b| *b == b'/') {
            return Err(Failure::BadArgument);
        }
        let split = whole.iter().rposition(|b| *b == b'/');
        let (before, name) = match split {
            Some(i) => (&whole[..i], &whole[i + 1..]),
            None => (&b""[..], whole),
        };
        if name == b"." || name == b".." || name.contains(&0) {
            return Err(Failure::BadArgument);
        }
        if name.len() > MAX_NAME {
            return Err(Failure::NameTooLong);
        }
        let directory = self.walk(start, before)?;
        if !self.node(directory).is_directory {
            return Err(Failure::NotDirectory);
        }
        Ok(Last {
            directory,
            name,
            must_be_directory,
        })
    }

    /// Whether entries of a directory can be added or removed.
    fn check_changeable(&self, directory: u32) -> Result<(), Failure> {
        match self.node(directory) {
            Node { removed: true, .. } => Err(Failure::NotFound),
            Node { fixed: true, .. } => Err(Failure::NotAllowed),
            _ => Ok(()),
        }
    }

    /// Adds an empty file or directory, for people. The name must be new.
    pub fn create(
        &mut self,
        directory: u32,
        name: &[u8],
        is_directory: bool,
        now: u64,
    ) -> Result<u32, Failure> {
        self.check_changeable(directory)?;
        self.check_owner(directory, is_directory)?;
        self.need_directory(directory)?;
        let parent = self.node(directory).inode;
        let mut inode = 0;
        if parent != 0 {
            self.free_place()?;
            self.check_unused(parent, name)?;
            let disk = self.disk();
            inode = disk
                .create(parent, name, is_directory, seconds(now))
                .map_err(failure)?;
        }
        let made = self.make(directory, name, is_directory, now)?;
        self.node_mut(made).inode = inode;
        Ok(made)
    }

    /// Makes sure that the disk has nothing with this name that was left out here.
    pub(crate) fn check_unused(&mut self, directory: u32, name: &[u8]) -> Result<(), Failure> {
        match self.disk().find(directory, name).map_err(failure)? {
            Some(_) => Err(Failure::Exists),
            None => Ok(()),
        }
    }

    /// Makes something that stands for a name in a directory, until nobody has it open.
    pub fn make_name(&mut self, directory: u32, name: &[u8]) -> Result<u32, Failure> {
        self.check_changeable(directory)?;
        let place = self.free_place()?;
        self.look_at = (place + 1) % self.nodes.len();
        let number = self.number();
        let mut node = Node {
            number,
            parent: directory,
            removed: true,
            is_name: true,
            name_length: name.len() as u8,
            ..Node::FREE
        };
        node.name[..name.len()].copy_from_slice(name);
        self.nodes[place] = node;
        self.open(directory);
        Ok(place as u32)
    }

    /// The file that has a name now, if that's what this stands for, or else the same node.
    pub fn file_of(&self, i: u32) -> Result<u32, Failure> {
        let node = self.node(i);
        if !node.is_name {
            return Ok(i);
        }
        let found = self.child(node.parent, node.name());
        let found = found.ok_or(Failure::NotFound)?;
        match self.node(found).is_directory {
            // Someone else made that, and the name was for a file.
            true => Err(Failure::NotAllowed),
            false => Ok(found),
        }
    }

    fn free_place(&self) -> Result<usize, Failure> {
        let mut places = (self.look_at..self.nodes.len()).chain(0..self.look_at);
        let place = places.find(|i| self.nodes[*i].number == 0);
        place.ok_or(Failure::NoSpace)
    }

    /// The same, but also in directories that are fixed.
    pub(crate) fn make(
        &mut self,
        directory: u32,
        name: &[u8],
        is_directory: bool,
        now: u64,
    ) -> Result<u32, Failure> {
        let place = self.free_place()?;
        self.look_at = (place + 1) % self.nodes.len();
        let number = self.number();
        self.nodes[place] = Node {
            number,
            modified: now,
            mode: match is_directory {
                true => DIRECTORY_MODE,
                false => FILE_MODE,
            },
            is_directory,
            fixed: self.node(directory).fixed,
            keeps_changes: self.node(directory).keeps_changes,
            ..Node::FREE
        };
        let new = place as u32;
        self.link(directory, new, name, now);
        self.node_mut(new).owner = self.find_owner(new);
        self.count_for_owner(new);
        Ok(new)
    }

    // The directories of downloaded programs.

    /// The directory of a program that something is in, or that it is itself.
    fn find_owner(&self, i: u32) -> u32 {
        let mut path = [NONE; 6];
        // From the bottom up, so the last ones are those at the top.
        let mut depth = 0;
        let mut here = i;
        while here != TOP {
            path[depth % 6] = here;
            depth += 1;
            here = self.node(here).parent;
        }
        let at = |level: usize| path[(depth - level) % 6];
        let mut homes = HOMES.as_bytes().split(|byte| *byte == b'/').skip(1);
        let [above, all] = downloads::PLACE.map(str::as_bytes);
        let is_owner = depth >= 6
            && self.node(at(6)).is_directory
            && self.node(at(5)).name() == all
            && self.node(at(4)).name() == above
            && homes.next() == Some(self.node(at(1)).name())
            && homes.next() == Some(self.node(at(2)).name());
        if is_owner { at(6) } else { NONE }
    }

    fn count_for_owner(&mut self, i: u32) {
        let (owner, bytes) = (self.node(i).owner, self.node(i).charge());
        if owner != NONE && owner != i {
            let owner = self.node_mut(owner);
            owner.owned_files += 1;
            owner.owned_bytes += bytes;
        }
    }

    /// Counts again what is in the directories of programs, after something moved there
    /// or away, or came from the disk. What the user puts there can be more than a program
    /// may have.
    pub(crate) fn count_owned(&mut self) {
        for node in self.nodes.iter_mut() {
            (node.owned_files, node.owned_bytes) = (0, 0);
        }
        for i in 1..self.count() {
            let node = self.node(i);
            if node.number == 0 {
                continue;
            }
            // The parent of a removed one can be gone, or another one by now.
            if !node.removed {
                self.node_mut(i).owner = self.find_owner(i);
            }
            self.count_for_owner(i);
        }
    }

    /// How many bytes the directory of one program can have.
    fn owner_limit(&self) -> u64 {
        match &self.disk {
            Some(disk) => u64::from(disk.blocks()) / downloads::PART_OF_DISK * PAGE as u64,
            None => downloads::BYTES_IN_MEMORY,
        }
    }

    /// Whether there is room for something new in a directory.
    fn check_owner(&self, directory: u32, is_directory: bool) -> Result<(), Failure> {
        let owner = self.node(directory).owner;
        if owner == NONE {
            return Ok(());
        }
        let owner = self.node(owner);
        let bytes = if is_directory { PAGE as u64 } else { 0 };
        match owner.owned_files < downloads::MAX_FILES
            && owner.owned_bytes + bytes <= self.owner_limit()
        {
            true => Ok(()),
            false => Err(Failure::NoSpace),
        }
    }

    /// The size that a file can have now.
    fn max_size(&self, i: u32) -> u64 {
        let node = self.node(i);
        match node.owner {
            NONE => MAX_SIZE,
            owner => {
                let left = self
                    .owner_limit()
                    .saturating_sub(self.node(owner).owned_bytes);
                MAX_SIZE.min(node.charge() + left)
            }
        }
    }

    /// Changes the size of a file, and what it counts for.
    fn change_size(&mut self, i: u32, size: u64) {
        let old = self.node(i).charge();
        self.node_mut(i).size = size;
        let (owner, new) = (self.node(i).owner, self.node(i).charge());
        if owner != NONE {
            let owner = self.node_mut(owner);
            owner.owned_bytes = owner.owned_bytes - old + new;
        }
    }

    /// Whether any program has something open.
    pub(crate) fn is_open(&self, i: u32) -> bool {
        self.node(i).opens > 0
    }

    /// Adds a file that someone else made.
    pub(crate) fn add_file(
        &mut self,
        directory: u32,
        name: &[u8],
        contents: Contents,
    ) -> Result<(), Failure> {
        let file = self.make(directory, name, false, 0)?;
        let file = self.node_mut(file);
        match contents {
            Contents::Image { start, size } => {
                file.in_image = true;
                (file.image_start, file.size) = (start, size as u64);
            }
            Contents::Store { hash_at, size } => {
                file.in_store = true;
                (file.image_start, file.size) = (hash_at, size);
            }
        }
        Ok(())
    }

    /// Has files from a store from now on. `list` says which.
    pub(crate) fn set_store(&mut self, store: Store<'a, D>, list: &'a [u8]) {
        self.store = Some((store, list));
    }

    /// Returns a file of the store that was damaged, once.
    pub(crate) fn take_damaged(&mut self) -> Option<u32> {
        let (store, list) = self.store.as_mut()?;
        let hash = store.take_damaged()?;
        let mut files = (0..).zip(self.nodes.iter());
        let found = files.find(|(_, node)| {
            let file = || list::read_hash(list, node.image_start, node.size);
            node.in_store && file().is_some_and(|file| file.hash == hash)
        });
        found.map(|(i, _)| i)
    }

    pub(crate) fn add_directory(&mut self, parent: u32, name: &[u8]) -> Result<u32, Failure> {
        self.make(parent, name, true, 0)
    }

    pub(crate) fn image(&self) -> &'a [u8] {
        self.image
    }

    /// Forgets everything in a directory. Only for one that is still as it was in the
    /// image, with nothing open.
    pub(crate) fn clear(&mut self, directory: u32) {
        for i in 0..self.count() {
            let mut above = self.node(i).parent;
            while above != TOP && above != directory {
                above = self.node(above).parent;
            }
            self.node_mut(i).pending = above == directory;
        }
        for node in self.nodes.iter_mut().filter(|node| node.pending) {
            *node = Node::FREE;
        }
        let directory = self.node_mut(directory);
        (directory.first, directory.last) = (NONE, NONE);
    }

    /// Forgets something that is still as it was in the image, and all below it.
    pub(crate) fn hide(&mut self, i: u32) {
        loop {
            // The lowest ones first. `clear` would also forget what is still pending.
            let mut last = i;
            while self.node(last).first != NONE {
                last = self.node(last).first;
            }
            self.unlink(last, 0);
            *self.node_mut(last) = Node::FREE;
            if last == i {
                return;
            }
        }
    }

    /// Puts a node at the end of a directory.
    fn link(&mut self, directory: u32, i: u32, name: &[u8], now: u64) {
        let place = self.number();
        let node = self.node_mut(i);
        node.name[..name.len()].copy_from_slice(name);
        node.name_length = name.len() as u8;
        (node.parent, node.next, node.place) = (directory, NONE, place);
        let parent = self.node_mut(directory);
        parent.modified = now;
        let last = core::mem::replace(&mut parent.last, i);
        match last {
            NONE => self.node_mut(directory).first = i,
            last => self.node_mut(last).next = i,
        }
    }

    fn unlink(&mut self, i: u32, now: u64) {
        let Node { parent, next, .. } = *self.node(i);
        let before = self.entries(parent).take_while(|e| *e != i).last();
        match before {
            None => self.node_mut(parent).first = next,
            Some(before) => self.node_mut(before).next = next,
        }
        if self.node(parent).last == i {
            self.node_mut(parent).last = before.unwrap_or(NONE);
        }
        self.node_mut(parent).modified = now;
    }

    /// Takes a file or an empty directory out of the tree.
    pub fn remove(&mut self, i: u32, now: u64) -> Result<(), Failure> {
        // The top itself can't get here, because no path ends in its name.
        self.check_changeable(self.node(i).parent)?;
        if self.node(i).first != NONE {
            return Err(Failure::NotEmpty);
        }
        self.forget_default(i)?;
        let node = *self.node(i);
        if node.inode != 0 {
            let parent = self.node(node.parent).inode;
            let removed = self.disk().remove(parent, node.name(), seconds(now));
            removed.map_err(failure)?;
        }
        self.drop_name(i, now);
        Ok(())
    }

    /// What the disk knows about this is already done.
    fn drop_name(&mut self, i: u32, now: u64) {
        self.unlink(i, now);
        self.node_mut(i).removed = true;
        self.free_if_unused(i);
    }

    /// Moves something, and replaces what has the new name.
    pub fn rename(&mut self, i: u32, to: &Last, now: u64) -> Result<(), Failure> {
        self.check_changeable(self.node(i).parent)?;
        self.check_changeable(to.directory)?;
        let is_directory = self.node(i).is_directory;
        // A directory can't go into itself.
        let mut above = to.directory;
        while above != TOP {
            if above == i {
                return Err(Failure::BadArgument);
            }
            above = self.node(above).parent;
        }
        let replaced = self.child(to.directory, to.name);
        match replaced {
            Some(same) if same == i => return Ok(()),
            Some(old) => match (is_directory, self.node(old).is_directory) {
                (true, false) => return Err(Failure::NotDirectory),
                (false, true) => return Err(Failure::IsDirectory),
                _ if self.node(old).first != NONE => return Err(Failure::NotEmpty),
                _ => {}
            },
            None => {}
        }
        if self.node(i).keeps_changes != self.node(to.directory).keeps_changes {
            return Err(Failure::Elsewhere);
        }
        if self.node(i).keeps_changes {
            // Some of what is in there is only in the image.
            if is_directory && self.node(i).has_default {
                return Err(Failure::Elsewhere);
            }
            self.leave_image(i, u64::MAX)?;
            self.need_directory(to.directory)?;
        }
        let node = *self.node(i);
        let from = self.node(node.parent).inode;
        let into = self.node(to.directory).inode;
        match (from, into) {
            (0, 0) => {}
            (0, _) | (_, 0) => return Err(Failure::Elsewhere),
            _ => {
                if replaced.is_none_or(|old| self.node(old).inode == 0) {
                    self.check_unused(into, to.name)?;
                }
                self.forget_default(i)?;
                let (from, into) = ((from, node.name()), (into, to.name));
                let moved = self.disk().rename(from, into, seconds(now));
                moved.map_err(failure)?;
            }
        }
        if let Some(old) = replaced {
            self.node_mut(i).has_default = self.node(old).has_default;
            self.drop_name(old, now);
        }
        self.unlink(i, now);
        self.link(to.directory, i, to.name, now);
        if is_directory || self.node(i).owner != self.find_owner(i) {
            self.count_owned();
        }
        Ok(())
    }

    /// Keeps a node until [`Self::close`].
    pub fn open(&mut self, i: u32) {
        self.node_mut(i).opens += 1;
    }

    pub fn close(&mut self, i: u32) {
        self.node_mut(i).opens -= 1;
        self.free_if_unused(i);
    }

    fn free_if_unused(&mut self, i: u32) {
        let Node {
            removed: true,
            opens: 0,
            // Or they would count for whatever gets this place next.
            owned_files: 0,
            mut content,
            inode,
            modified,
            owner,
            is_name,
            parent,
            ..
        } = *self.node(i)
        else {
            return;
        };
        if is_name {
            *self.node_mut(i) = Node::FREE;
            return self.close(parent);
        }
        self.pages.cut(&mut content, 0);
        if inode != 0 {
            // If that fails, the room stays taken until someone checks the disk.
            let _ = self.disk().free(inode, seconds(modified));
        }
        let bytes = self.node(i).charge();
        *self.node_mut(i) = Node::FREE;
        if owner != NONE && owner != i {
            let node = self.node_mut(owner);
            node.owned_files -= 1;
            node.owned_bytes -= bytes;
            // It can be waiting only for this.
            self.free_if_unused(owner);
        }
    }

    /// Gives a part of a file to `out`, as [`Pages::read`] does. Returns how many
    /// bytes there were.
    pub fn read(
        &mut self,
        i: u32,
        offset: u64,
        length: usize,
        mut out: impl FnMut(usize, &[u8]),
    ) -> Result<usize, Failure> {
        let file = &self.nodes[i as usize];
        let length = file.size.saturating_sub(offset).min(length as u64) as usize;
        if length == 0 {
            return Ok(0);
        }
        if file.inode != 0 {
            let inode = file.inode;
            return self
                .disk()
                .read(inode, offset, length, out)
                .map_err(failure);
        }
        if file.in_store {
            let (store, list) = self.store.as_mut().ok_or(Failure::Broken)?;
            let file = list::read_hash(list, file.image_start, file.size);
            let file = file.ok_or(Failure::Broken)?;
            return store.read(&file, offset, length, out).map_err(failure);
        }
        if file.in_image {
            let start = file.image_start + offset as usize;
            out(0, &self.image[start..start + length]);
        } else {
            self.pages.read(file.content, offset, length, out);
        }
        Ok(length)
    }

    /// Copies the first `keep` bytes of a file from the image, so that it can
    /// change.
    fn leave_image(&mut self, i: u32, keep: u64) -> Result<(), Failure> {
        let file = self.node(i);
        if !file.in_image {
            return Ok(());
        }
        // One that was removed stays in memory until it's closed.
        if file.keeps_changes && !file.removed {
            return self.copy_to_disk(i, keep);
        }
        let size = file.size.min(keep);
        let old = &self.image[file.image_start..][..size as usize];
        let mut content = Content::EMPTY;
        let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&old[at..at + to.len()]);
        if self.pages.write(&mut content, 0, old.len(), copy) < old.len() {
            self.pages.cut(&mut content, 0);
            return Err(Failure::NoSpace);
        }
        let file = self.node_mut(i);
        file.in_image = false;
        file.content = content;
        self.change_size(i, size);
        Ok(())
    }

    /// Has `input` write a part of a file, as [`Pages::write`] does. Returns how
    /// many bytes that were.
    pub fn write(
        &mut self,
        i: u32,
        offset: u64,
        length: usize,
        now: u64,
        input: impl FnMut(usize, &mut [u8]),
    ) -> Result<usize, Failure> {
        if length == 0 {
            return Ok(0);
        }
        let end = offset.checked_add(length as u64);
        if end.is_none_or(|end| end > MAX_SIZE) {
            return Err(Failure::NoSpace);
        }
        self.leave_image(i, u64::MAX)?;
        // As if the disk was full.
        let left = self.max_size(i).saturating_sub(offset);
        let length = length.min(usize::try_from(left).unwrap_or(usize::MAX));
        if length == 0 {
            return Err(Failure::NoSpace);
        }
        let Node {
            mut content, inode, ..
        } = *self.node(i);
        let done = if inode != 0 {
            let disk = self.disk();
            let written = disk.write(inode, offset, length, seconds(now), input);
            written.map_err(failure)?
        } else {
            self.pages.write(&mut content, offset, length, input)
        };
        let file = self.node_mut(i);
        file.content = content;
        if done == 0 {
            return Err(Failure::NoSpace);
        }
        file.modified = now;
        let size = file.size.max(offset + done as u64);
        self.change_size(i, size);
        Ok(done)
    }

    pub fn resize(&mut self, i: u32, size: u64, now: u64) -> Result<(), Failure> {
        if size > self.max_size(i) && size > self.node(i).size {
            return Err(Failure::NoSpace);
        }
        self.leave_image(i, size)?;
        let Node {
            mut content, inode, ..
        } = *self.node(i);
        if inode != 0 {
            let resized = self.disk().resize(inode, size, seconds(now));
            resized.map_err(failure)?;
        }
        self.pages.cut(&mut content, size);
        let file = self.node_mut(i);
        (file.content, file.modified) = (content, now);
        self.change_size(i, size);
        Ok(())
    }

    /// Keeps permission bits, on the disk too if it's there.
    pub fn set_mode(&mut self, i: u32, mode: u16, now: u64) -> Result<(), Failure> {
        self.leave_image(i, u64::MAX)?;
        if self.node(i).is_directory && !self.node(i).removed {
            self.need_directory(i)?;
        }
        let inode = self.node(i).inode;
        let mode = match inode {
            // The same as what the disk keeps.
            0 => mode & 0o1777,
            _ => {
                let disk = self.disk();
                let changed = disk.set_mode(inode, mode, seconds(now));
                changed.map_err(failure)?;
                disk.inode(inode).map_err(failure)?.permissions()
            }
        };
        self.node_mut(i).mode = mode;
        Ok(())
    }

    /// Gives the entries of a directory after `place` to `out`, in the format of
    /// [`entry`], as many as there is room for. Leaves out those that `is_shown` says no to.
    pub fn list(
        &self,
        directory: u32,
        place: u64,
        room: usize,
        is_shown: impl Fn(&[u8]) -> bool,
        mut out: impl FnMut(usize, &[u8]),
    ) -> Result<usize, Failure> {
        let mut used = 0;
        let entries = self.entries(directory).map(|i| self.node(i));
        let mut entries = entries.filter(|node| is_shown(node.name()));
        for node in entries.by_ref().skip_while(|n| n.place <= place) {
            const LARGEST: usize = entry::size(MAX_NAME);
            let mut bytes = [0; LARGEST];
            let name = node.name();
            bytes[entry::PLACE..][..8].copy_from_slice(&node.place.to_le_bytes());
            bytes[entry::NUMBER..][..8].copy_from_slice(&node.number.to_le_bytes());
            bytes[entry::KIND] = node.kind() as u8;
            bytes[entry::LENGTH] = node.name_length;
            bytes[entry::NAME..][..name.len()].copy_from_slice(name);
            let size = entry::size(name.len());
            if used + size > room {
                if used == 0 {
                    return Err(Failure::BadArgument);
                }
                break;
            }
            out(used, &bytes[..size]);
            used += size;
        }
        Ok(used)
    }
}

/// The disk counts in seconds.
pub(crate) fn seconds(milliseconds: u64) -> u32 {
    (milliseconds / 1000).try_into().unwrap_or(u32::MAX)
}

pub(crate) fn failure(problem: Problem) -> Failure {
    match problem {
        Problem::Full => Failure::NoSpace,
        Problem::NotEmpty => Failure::NotEmpty,
        Problem::Damaged | Problem::Broken | Problem::Unsupported => Failure::Broken,
    }
}

/// The last part of a path, which doesn't have to exist.
#[derive(Clone, Copy)]
pub struct Last<'p> {
    pub directory: u32,
    pub name: &'p [u8],
    /// Whether the path ends in a slash.
    pub must_be_directory: bool,
}
