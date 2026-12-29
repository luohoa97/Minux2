//! The tree of files and directories.
//!
//! At the top are only `/usr`, `/etc` and `/var`. Nobody can change what is in
//! `/usr`, or add to the top. Files from the image stay where the bootloader put
//! them until someone writes to them.

use crate::content::{Content, MAX_SIZE, Memory, Pages};
use files_protocol::{Failure, MAX_NAME, entry, node};

/// More than fit in a [`crate::server::Grant`] make no sense.
pub const MAX_NODES: usize = 4096;

/// How many bits the number of a node has.
pub const NUMBER_BITS: u32 = 44;

/// The top directory. As a link to another node, this number means that there is
/// none, because nothing contains the top.
pub const TOP: u32 = 0;
const NONE: u32 = 0;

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
    modified: u64,
    size: u64,
    /// Where it starts in the image, if it's still in there.
    image_start: usize,
    content: Content,
    parent: u32,
    next: u32,
    /// The first and the last entry of a directory.
    first: u32,
    last: u32,
    /// How often it's open. A removed node stays until that's 0.
    opens: u32,
    is_directory: bool,
    in_image: bool,
    /// Whether nobody may change it, or add to it.
    fixed: bool,
    removed: bool,
    name_length: u8,
    name: [u8; MAX_NAME],
}

impl Node {
    pub const FREE: Self = Self {
        number: 0,
        place: 0,
        modified: 0,
        size: 0,
        image_start: 0,
        content: Content::EMPTY,
        parent: NONE,
        next: NONE,
        first: NONE,
        last: NONE,
        opens: 0,
        is_directory: false,
        in_image: false,
        fixed: false,
        removed: false,
        name_length: 0,
        name: [0; MAX_NAME],
    };

    fn name(&self) -> &[u8] {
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

    pub fn is_directory(&self) -> bool {
        self.is_directory
    }

    pub fn is_fixed(&self) -> bool {
        self.fixed
    }

    pub fn is_removed(&self) -> bool {
        self.removed
    }

    pub fn kind(&self) -> u64 {
        match self.is_directory {
            true => node::DIRECTORY,
            false => node::FILE,
        }
    }
}

pub struct Tree<'a, M> {
    nodes: &'a mut [Node],
    pages: Pages<M>,
    image: &'a [u8],
    next_number: u64,
    /// Where to look for a free node first.
    look_at: usize,
}

impl<'a, M: Memory> Tree<'a, M> {
    /// Makes one with only the three directories. `nodes` must all be free, with
    /// room for at least those. Numbers of nodes count up from `first_number`.
    pub fn new(nodes: &'a mut [Node], memory: M, image: &'a [u8], first_number: u64) -> Self {
        assert!(nodes.len() > TOP_NAMES.len() && nodes.len() <= MAX_NODES);
        let mut tree = Self {
            nodes,
            pages: Pages::new(memory),
            image,
            next_number: first_number.max(1),
            look_at: 0,
        };
        let number = tree.number();
        tree.nodes[TOP as usize] = Node {
            number,
            is_directory: true,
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

    fn node_mut(&mut self, i: u32) -> &mut Node {
        &mut self.nodes[i as usize]
    }

    fn number(&mut self) -> u64 {
        let number = (self.next_number & ((1 << NUMBER_BITS) - 1)).max(1);
        self.next_number += 1;
        number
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
        self.make(directory, name, is_directory, now)
    }

    /// The same, but also in directories that are fixed.
    fn make(
        &mut self,
        directory: u32,
        name: &[u8],
        is_directory: bool,
        now: u64,
    ) -> Result<u32, Failure> {
        let count = self.nodes.len();
        let mut places = (self.look_at..count).chain(0..self.look_at);
        let place = places.find(|i| self.nodes[*i].number == 0);
        let place = place.ok_or(Failure::NoSpace)?;
        self.look_at = (place + 1) % count;
        let number = self.number();
        self.nodes[place] = Node {
            number,
            modified: now,
            is_directory,
            fixed: self.node(directory).fixed,
            ..Node::FREE
        };
        self.link(directory, place as u32, name, now);
        Ok(place as u32)
    }

    /// Adds a file from the image. Its contents are at a place in there.
    pub(crate) fn add_from_image(
        &mut self,
        directory: u32,
        name: &[u8],
        start: usize,
        size: usize,
    ) -> Result<(), Failure> {
        let file = self.make(directory, name, false, 0)?;
        let file = self.node_mut(file);
        file.in_image = true;
        (file.image_start, file.size) = (start, size as u64);
        Ok(())
    }

    pub(crate) fn add_directory(&mut self, parent: u32, name: &[u8]) -> Result<u32, Failure> {
        self.make(parent, name, true, 0)
    }

    pub(crate) fn image(&self) -> &'a [u8] {
        self.image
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
        self.unlink(i, now);
        self.node_mut(i).removed = true;
        self.free_if_unused(i);
        Ok(())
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
        match self.child(to.directory, to.name) {
            Some(same) if same == i => return Ok(()),
            Some(old) => {
                match (is_directory, self.node(old).is_directory) {
                    (true, false) => return Err(Failure::NotDirectory),
                    (false, true) => return Err(Failure::IsDirectory),
                    _ => {}
                }
                self.remove(old, now)?;
            }
            None => {}
        }
        self.unlink(i, now);
        self.link(to.directory, i, to.name, now);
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
            mut content,
            ..
        } = *self.node(i)
        else {
            return;
        };
        self.pages.cut(&mut content, 0);
        *self.node_mut(i) = Node::FREE;
    }

    /// Gives a part of a file to `out`, as [`Pages::read`] does. Returns how many
    /// bytes there were.
    pub fn read(
        &self,
        i: u32,
        offset: u64,
        length: usize,
        mut out: impl FnMut(usize, &[u8]),
    ) -> usize {
        let file = self.node(i);
        let length = file.size.saturating_sub(offset).min(length as u64) as usize;
        if length == 0 {
            return 0;
        }
        if file.in_image {
            let start = file.image_start + offset as usize;
            out(0, &self.image[start..start + length]);
        } else {
            self.pages.read(file.content, offset, length, out);
        }
        length
    }

    /// Copies the first `keep` bytes of a file from the image, so that it can
    /// change.
    fn leave_image(&mut self, i: u32, keep: u64) -> Result<(), Failure> {
        let file = self.node(i);
        if !file.in_image {
            return Ok(());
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
        (file.content, file.size) = (content, size);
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
        let mut content = self.node(i).content;
        let done = self.pages.write(&mut content, offset, length, input);
        let file = self.node_mut(i);
        file.content = content;
        if done == 0 {
            return Err(Failure::NoSpace);
        }
        file.size = file.size.max(offset + done as u64);
        file.modified = now;
        Ok(done)
    }

    pub fn resize(&mut self, i: u32, size: u64, now: u64) -> Result<(), Failure> {
        if size > MAX_SIZE {
            return Err(Failure::NoSpace);
        }
        self.leave_image(i, size)?;
        let mut content = self.node(i).content;
        self.pages.cut(&mut content, size);
        let file = self.node_mut(i);
        (file.content, file.size, file.modified) = (content, size, now);
        Ok(())
    }

    /// Gives the entries of a directory after `place` to `out`, in the format of
    /// [`entry`], as many as there is room for.
    pub fn list(
        &self,
        directory: u32,
        place: u64,
        room: usize,
        mut out: impl FnMut(usize, &[u8]),
    ) -> Result<usize, Failure> {
        let mut used = 0;
        let mut entries = self.entries(directory).map(|i| self.node(i));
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

/// The last part of a path, which doesn't have to exist.
#[derive(Clone, Copy)]
pub struct Last<'p> {
    pub directory: u32,
    pub name: &'p [u8],
    /// Whether the path ends in a slash.
    pub must_be_directory: bool,
}
