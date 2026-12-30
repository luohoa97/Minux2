//! Who may do what: the programs that are connected, and what each has open.

use crate::{
    archive::{self, Problem},
    content::Memory,
    locks::Locks,
    mount::{self, LeftOut},
    settings,
    tree::{NUMBER_BITS, Node, TOP, Tree, failure, seconds},
};
use abi::rights::{READ, WRITE};
use ext2::{Disk, Ext2};
use files_protocol::{Failure, WITHOUT_PRIVATE, flags, is_private, lock, node};
use store::Store;

/// How much one program can have open.
pub const MAX_OPEN: usize = 128;

/// What a capability allows that can be handed from one program to another. All of
/// it fits in a badge, so nothing has to keep track of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    node: u32,
    /// Tells apart nodes that had the same place one after the other.
    number: u64,
    rights: u8,
}

/// Says where the usual directories of a home are, for programs. Qt and GLib read it.
const HOME_LIST: &[u8] = b".config/user-dirs.dirs";
/// What `HOME_LIST` calls each of them, and their names.
const HOME_DIRECTORIES: [(&[u8], &[u8]); 6] = [
    (b"DESKTOP", b"Desktop"),
    (b"DOCUMENTS", b"Documents"),
    (b"DOWNLOAD", b"Downloads"),
    (b"MUSIC", b"Music"),
    (b"PICTURES", b"Pictures"),
    (b"VIDEOS", b"Videos"),
];

const RIGHTS: u8 = READ | WRITE;
/// Everything that can be in the `rights` of a grant or handle.
const ALL_BITS: u8 = RIGHTS | WITHOUT_PRIVATE;
const NODE_BITS: u32 = 15;
const RIGHTS_BITS: u32 = 3;
const _: () = assert!(crate::tree::MAX_NODES <= 1 << NODE_BITS);
const _: () = assert!(ALL_BITS < 1 << RIGHTS_BITS);

impl Grant {
    /// How many bits [`Self::pack`] needs.
    pub const BITS: u32 = NUMBER_BITS + NODE_BITS + RIGHTS_BITS;

    pub fn pack(self) -> u64 {
        (self.number << NODE_BITS | u64::from(self.node)) << RIGHTS_BITS | u64::from(self.rights)
    }

    pub fn unpack(bits: u64) -> Self {
        let node = bits >> RIGHTS_BITS & ((1 << NODE_BITS) - 1);
        Self {
            node: node as u32,
            number: bits >> (RIGHTS_BITS + NODE_BITS) & ((1 << NUMBER_BITS) - 1),
            rights: bits as u8 & ALL_BITS,
        }
    }
}

/// Something that a program has open.
#[derive(Clone, Copy)]
struct Handle {
    node: u32,
    /// None if it isn't in use. Everything open has at least one.
    rights: u8,
}

const CLOSED: Handle = Handle { node: 0, rights: 0 };

/// What one program has open and locked. All zeros at first, like [`Node::FREE`].
#[derive(Clone, Copy)]
pub struct Client([Handle; MAX_OPEN], Locks);

impl Client {
    pub const NEW: Self = Self([CLOSED; MAX_OPEN], Locks::NEW);
}

/// What is at a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub size: u64,
    pub kind: u64,
    /// Without the right to write if nobody can.
    pub rights: u8,
    pub number: u64,
    /// In milliseconds since the start, or 0 if it hasn't changed since then.
    pub modified: u64,
    /// When it last changed before that, in seconds since 1970, or 0 if nobody knows.
    pub old_date: u32,
    /// The permission bits, which have nothing to do with the rights.
    pub mode: u16,
}

pub struct Server<'a, M, D> {
    tree: Tree<'a, M, D>,
    clients: &'a mut [Client],
}

impl<'a, M: Memory, D: Disk> Server<'a, M, D> {
    /// See [`Tree::new`]. The clients must be new.
    pub fn new(
        nodes: &'a mut [Node],
        clients: &'a mut [Client],
        memory: M,
        image: &'a [u8],
        first_number: u64,
    ) -> Self {
        Self {
            tree: Tree::new(nodes, memory, image, first_number),
            clients,
        }
    }

    /// Adds the files of the image. See [`archive::load`].
    pub fn load(&mut self, report: impl FnMut(&[u8], Problem)) {
        archive::load(&mut self.tree, report);
        self.tree.count_owned();
    }

    /// Has the files of `/usr` in a store from now on. The list says which, and must be
    /// the right one. See [`archive::load_list`].
    pub fn add_store(
        &mut self,
        store: Store<'a, D>,
        list: &'a [u8],
        report: impl FnMut(&[u8], Problem),
    ) {
        self.tree.set_store(store, list);
        archive::load_list(&mut self.tree, list, report);
    }

    /// Returns the name of a file in the store that turned out to be damaged, once.
    pub fn take_damaged(&mut self) -> Option<&[u8]> {
        let file = self.tree.take_damaged()?;
        Some(self.tree.node(file).name())
    }

    /// Has `/var` on a disk from now on. See [`mount::mount`].
    pub fn mount(
        &mut self,
        disk: Ext2<'a, D>,
        report: impl FnMut(&[u8], LeftOut),
    ) -> Result<(), ext2::Problem> {
        mount::mount(&mut self.tree, disk, report)
    }

    /// Has only the home of one user, which is all that is on this disk. See
    /// [`mount::mount_home`].
    pub fn mount_home(
        &mut self,
        name: &[u8],
        disk: Ext2<'a, D>,
        report: impl FnMut(&[u8], LeftOut),
    ) -> Result<(), ext2::Problem> {
        mount::mount_home(&mut self.tree, name, disk, report)
    }

    /// Keeps changes to `/etc` on the same disk from now on. See [`settings::mount`].
    pub fn mount_settings(
        &mut self,
        report: impl FnMut(&[u8], LeftOut),
    ) -> Result<(), ext2::Problem> {
        settings::mount(&mut self.tree, report)
    }

    /// Makes changes so far safe, even if the computer loses its power. Call this now
    /// and then. When nothing changed since the last time, the disk also says that it's
    /// in order.
    pub fn keep_safe(&mut self, now: u64) -> Result<(), ext2::Problem> {
        match &mut self.tree.disk {
            Some(disk) if disk.has_journal() && disk.has_changes() => disk.commit(),
            _ => self.settle(now),
        }
    }

    /// The same, for a program that waits for it. Any open file will do.
    pub fn save(&mut self, client: usize, open: u64) -> Result<(), Failure> {
        self.handle(client, open)?;
        match &mut self.tree.disk {
            Some(disk) if disk.has_changes() => disk.commit().map_err(failure),
            _ => Ok(()),
        }
    }

    /// How much fits on the disk, and how much is free. See [`files_protocol::ROOM`].
    pub fn room(&mut self, client: usize, open: u64) -> Result<[u64; 4], Failure> {
        self.handle(client, open)?;
        let nodes = self.tree.count_free();
        let Some(disk) = &mut self.tree.disk else {
            return Ok([0; 4]);
        };
        let (blocks, inodes) = disk.count_free().map_err(failure)?;
        let all = [disk.blocks(), blocks, disk.inodes(), inodes.min(nodes)];
        Ok(all.map(u64::from))
    }

    /// Finishes everything, and has the disk say that it's in order.
    pub fn settle(&mut self, now: u64) -> Result<(), ext2::Problem> {
        match &mut self.tree.disk {
            Some(disk) => disk.settle(seconds(now)),
            None => Ok(()),
        }
    }

    /// Makes a grant of an absolute path, for whoever decides who gets what.
    pub fn grant(&self, path: &[u8], rights: u8) -> Result<Grant, Failure> {
        let path = path.strip_prefix(b"/").ok_or(Failure::BadArgument)?;
        let node = self.tree.walk(TOP, path)?;
        self.make_grant(node, rights)
    }

    /// Makes the directories of an absolute path that are missing.
    pub fn make_path(&mut self, path: &[u8], now: u64) -> Result<(), Failure> {
        let path = path.strip_prefix(b"/").ok_or(Failure::BadArgument)?;
        self.make_directories(TOP, path, now)
    }

    fn make_directories(&mut self, mut at: u32, path: &[u8], now: u64) -> Result<(), Failure> {
        for name in path.split(|byte| *byte == b'/').filter(|n| !n.is_empty()) {
            at = match self.tree.walk(at, name) {
                Err(Failure::NotFound) => {
                    let last = self.tree.walk_to_last(at, name)?;
                    self.tree.create(last.directory, last.name, true, now)?
                }
                result => result?,
            };
        }
        Ok(())
    }

    /// Makes the usual directories in a home, such as `Documents`, and the list of them, like
    /// `xdg-user-dirs` does. Only once: with the list, a directory that the user deleted
    /// stays away.
    pub fn furnish(&mut self, home: &[u8], now: u64) -> Result<(), Failure> {
        let home = home.strip_prefix(b"/").ok_or(Failure::BadArgument)?;
        let home = self.tree.walk(TOP, home)?;
        match self.tree.walk(home, HOME_LIST) {
            Err(Failure::NotFound) => {}
            // An empty one is from when the disk was full.
            Ok(list) if self.tree.node(list).size() == 0 => {}
            result => return result.map(|_| ()),
        }
        for (_, name) in HOME_DIRECTORIES {
            self.make_directories(home, name, now)?;
        }
        let end = HOME_LIST.iter().position(|byte| *byte == b'/');
        self.make_directories(home, &HOME_LIST[..end.expect("it's in a directory")], now)?;
        let list = match self.tree.walk(home, HOME_LIST) {
            Err(Failure::NotFound) => {
                let last = self.tree.walk_to_last(home, HOME_LIST)?;
                self.tree.create(last.directory, last.name, false, now)?
            }
            result => result?,
        };
        let (mut text, mut length) = ([0; 256], 0);
        for (kind, name) in HOME_DIRECTORIES {
            for part in [b"XDG_", kind, b"_DIR=\"$HOME/", name, b"\"\n"] {
                text[length..length + part.len()].copy_from_slice(part);
                length += part.len();
            }
        }
        self.tree.write(list, 0, length, now, |at, to| {
            to.copy_from_slice(&text[at..at + to.len()]);
        })?;
        Ok(())
    }

    fn make_grant(&self, node: u32, rights: u8) -> Result<Grant, Failure> {
        if rights & RIGHTS == 0 {
            return Err(Failure::NotAllowed);
        }
        Ok(Grant {
            node,
            number: self.tree.node(node).number(),
            rights: rights & ALL_BITS,
        })
    }

    fn handle(&self, client: usize, open: u64) -> Result<Handle, Failure> {
        let handles = &self.clients[client].0;
        let handle = usize::try_from(open).ok().and_then(|i| handles.get(i));
        let handle = handle.filter(|handle| handle.rights != 0);
        handle.copied().ok_or(Failure::BadArgument)
    }

    fn free_handle(&self, client: usize) -> Result<usize, Failure> {
        let handles = &self.clients[client].0;
        let free = handles.iter().position(|handle| handle.rights == 0);
        free.ok_or(Failure::TooManyOpen)
    }

    fn add(&mut self, client: usize, i: usize, node: u32, rights: u8) -> u64 {
        self.tree.open(node);
        self.clients[client].0[i] = Handle { node, rights };
        i as u64
    }

    /// Opens a grant.
    pub fn adopt(&mut self, client: usize, grant: Grant) -> Result<u64, Failure> {
        let i = self.free_handle(client)?;
        // It could be from before a restart, and from a different table.
        let node = self.tree.find(grant.node, grant.number);
        let node = node.ok_or(Failure::NotFound)?;
        if grant.rights & RIGHTS == 0 {
            return Err(Failure::NotAllowed);
        }
        Ok(self.add(client, i, node, grant.rights))
    }

    pub fn share(&self, client: usize, open: u64, rights: u8) -> Result<Grant, Failure> {
        let handle = self.handle(client, open)?;
        let limit = (handle.rights | rights) & WITHOUT_PRIVATE;
        self.make_grant(handle.node, handle.rights & rights & RIGHTS | limit)
    }

    pub fn open(
        &mut self,
        client: usize,
        at: u64,
        path: &[u8],
        wanted: u64,
        now: u64,
    ) -> Result<u64, Failure> {
        const ALL: u64 = flags::NAME << 1;
        let at = self.handle(client, at)?;
        let has = |flag| wanted & flag != 0;
        let rights = wanted as u8 & RIGHTS;
        if wanted >= ALL
            || rights == 0
            || has(flags::TRUNCATE) && !has(flags::WRITE)
            || has(flags::DIRECTORY) && has(flags::CREATE | flags::TRUNCATE)
            || has(flags::NAME) && wanted & !u64::from(RIGHTS) != flags::NAME
        {
            return Err(Failure::BadArgument);
        }
        if rights & !at.rights != 0 {
            return Err(Failure::NotAllowed);
        }
        self.check_private(at, path)?;
        let i = self.free_handle(client)?;
        if has(flags::NAME) {
            let node = self.name(at, path)?;
            return Ok(self.add(client, i, node, rights));
        }
        let node = match self.walk(at.node, path) {
            Ok(_) if has(flags::CREATE) && has(flags::EXCLUSIVE) => return Err(Failure::Exists),
            Err(Failure::NotFound) if has(flags::CREATE) && self.tree.node(at.node).is_name() => {
                may_write(at)?;
                let name = *self.tree.node(at.node);
                self.tree.create(name.parent(), name.name(), false, now)?
            }
            Err(Failure::NotFound) if has(flags::CREATE) => {
                let last = self.tree.walk_to_last(at.node, path)?;
                if last.must_be_directory {
                    return Err(Failure::IsDirectory);
                }
                may_write(at)?;
                self.tree.create(last.directory, last.name, false, now)?
            }
            found => found?,
        };
        let found = self.tree.node(node);
        match (found.is_directory(), has(flags::DIRECTORY)) {
            (false, true) => return Err(Failure::NotDirectory),
            (true, false) if has(flags::WRITE) => return Err(Failure::IsDirectory),
            _ => {}
        }
        // What is in the top directory can change, though the top can't.
        if has(flags::WRITE) && found.is_fixed() && node != TOP {
            return Err(Failure::NotAllowed);
        }
        if has(flags::TRUNCATE) {
            self.tree.resize(node, 0, now)?;
        }
        // Whoever opens the same directory again finds no more in it.
        let limit = match node == at.node {
            true => at.rights & WITHOUT_PRIVATE,
            false => 0,
        };
        Ok(self.add(client, i, node, rights | limit))
    }

    /// Fails if a path leads through something private that whoever has this open must not
    /// find. Private is only what is right inside.
    fn check_private(&self, at: Handle, path: &[u8]) -> Result<(), Failure> {
        if at.rights & WITHOUT_PRIVATE == 0 {
            return Ok(());
        }
        let mut depth = 0u32;
        for name in path.split(|byte| *byte == b'/') {
            match name {
                b"" | b"." => {}
                // It can't lead further up, see [`Tree::walk`].
                b".." => depth = depth.saturating_sub(1),
                name if depth == 0 && is_private(name) => return Err(Failure::NotAllowed),
                _ => depth += 1,
            }
        }
        Ok(())
    }

    /// Follows a path. With an empty one from a name, that's the file with that name.
    fn walk(&self, start: u32, path: &[u8]) -> Result<u32, Failure> {
        let found = self.tree.walk(start, path)?;
        self.tree.file_of(found)
    }

    /// Makes something that stands for the last part of a path.
    fn name(&mut self, at: Handle, path: &[u8]) -> Result<u32, Failure> {
        may_write(at)?;
        let last = self.tree.walk_to_last(at.node, path)?;
        let found = self.tree.child(last.directory, last.name);
        if last.must_be_directory || found.is_some_and(|i| self.tree.node(i).is_directory()) {
            return Err(Failure::IsDirectory);
        }
        self.tree.make_name(last.directory, last.name)
    }

    pub fn close(&mut self, client: usize, open: u64) -> Result<(), Failure> {
        let handle = self.handle(client, open)?;
        self.clients[client].0[open as usize] = CLOSED;
        // As POSIX has it, also if the program has the same file open again.
        self.clients[client].1.drop_all(handle.node);
        self.tree.close(handle.node);
        Ok(())
    }

    /// Closes everything that a program has open.
    pub fn disconnect(&mut self, client: usize) {
        for open in 0..MAX_OPEN {
            // Most aren't in use.
            let _ = self.close(client, open as u64);
        }
    }

    /// An open file, if it may be used like that.
    fn file(&self, client: usize, open: u64, right: u8) -> Result<u32, Failure> {
        let handle = self.handle(client, open)?;
        let node = self.tree.node(handle.node);
        if node.is_directory() {
            return Err(Failure::IsDirectory);
        }
        // It has to be opened first, like any path.
        if node.is_name() {
            return Err(Failure::BadArgument);
        }
        if handle.rights & right == 0 || right == WRITE && node.is_fixed() {
            return Err(Failure::NotAllowed);
        }
        Ok(handle.node)
    }

    /// The number and size of an open file, if a program may read it and it never changes.
    pub fn unchanging(&self, client: usize, open: u64) -> Result<(u32, u64), Failure> {
        let file = self.file(client, open, READ)?;
        let node = self.tree.node(file);
        match node.is_in_store() {
            true => Ok((file, node.size())),
            false => Err(Failure::NotAllowed),
        }
    }

    /// Gives a part of a file to `out`, in parts with where they start. Returns how
    /// many bytes there were.
    pub fn read(
        &mut self,
        client: usize,
        open: u64,
        offset: u64,
        length: usize,
        out: impl FnMut(usize, &[u8]),
    ) -> Result<usize, Failure> {
        let file = self.file(client, open, READ)?;
        self.tree.read(file, offset, length, out)
    }

    /// Has `input` write a part of a file, or at its end without an offset. Returns
    /// how many bytes that were, and where they end.
    pub fn write(
        &mut self,
        client: usize,
        open: u64,
        offset: Option<u64>,
        length: usize,
        now: u64,
        input: impl FnMut(usize, &mut [u8]),
    ) -> Result<(usize, u64), Failure> {
        let file = self.file(client, open, WRITE)?;
        let offset = offset.unwrap_or_else(|| self.tree.node(file).size());
        let count = self.tree.write(file, offset, length, now, input)?;
        Ok((count, offset + count as u64))
    }

    pub fn resize(&mut self, client: usize, open: u64, size: u64, now: u64) -> Result<(), Failure> {
        let file = self.file(client, open, WRITE)?;
        self.tree.resize(file, size, now)
    }

    /// Locks or unlocks a part of a file. Returns the kind of another program's lock if that
    /// is in the way.
    pub fn lock(
        &mut self,
        client: usize,
        open: u64,
        part: (u64, u64),
        kind: u64,
    ) -> Result<Option<u64>, Failure> {
        let (needed, is_write) = match kind & !lock::ASK {
            lock::READ => (READ, false),
            lock::WRITE => (WRITE, true),
            lock::NONE if kind == lock::NONE => (RIGHTS, false),
            _ => return Err(Failure::BadArgument),
        };
        if part.0 >= part.1 {
            return Err(Failure::BadArgument);
        }
        let file = self.file(client, open, needed)?;
        if kind == lock::NONE {
            self.clients[client].1.set(file, part, None)?;
            return Ok(None);
        }
        let others = (0..).zip(&*self.clients).filter(|(i, _)| *i != client);
        let mut others = others.map(|(_, other)| other);
        let stopped = others.find_map(|other| other.1.stops(file, part, is_write));
        if stopped.is_none() && kind & lock::ASK == 0 {
            self.clients[client].1.set(file, part, Some(is_write))?;
        }
        Ok(stopped)
    }

    /// Keeps permission bits for something, which is a change to it like any other. They
    /// never decide anything.
    pub fn set_mode(
        &mut self,
        client: usize,
        at: u64,
        path: &[u8],
        mode: u16,
        now: u64,
    ) -> Result<(), Failure> {
        let at = self.handle(client, at)?;
        may_write(at)?;
        self.check_private(at, path)?;
        let node = self.walk(at.node, path)?;
        if self.tree.node(node).is_fixed() {
            return Err(Failure::NotAllowed);
        }
        self.tree.set_mode(node, mode, now)
    }

    pub fn status(&self, client: usize, at: u64, path: &[u8]) -> Result<Status, Failure> {
        let at = self.handle(client, at)?;
        if !path.is_empty() {
            may_read(at)?;
        }
        self.check_private(at, path)?;
        let i = self.walk(at.node, path)?;
        let node = self.tree.node(i);
        let lost = match node.is_fixed() && i != TOP {
            true => WRITE,
            false => 0,
        };
        Ok(Status {
            size: node.size(),
            kind: node.kind(),
            rights: at.rights & RIGHTS & !lost,
            number: node.number(),
            modified: node.modified(),
            old_date: node.old_date(),
            mode: node.mode(),
        })
    }

    /// Lists a part of a directory. See [`Tree::list`].
    pub fn list(
        &self,
        client: usize,
        open: u64,
        place: u64,
        room: usize,
        out: impl FnMut(usize, &[u8]),
    ) -> Result<usize, Failure> {
        let handle = self.handle(client, open)?;
        may_read(handle)?;
        if !self.tree.node(handle.node).is_directory() {
            return Err(Failure::NotDirectory);
        }
        let hides = handle.rights & WITHOUT_PRIVATE != 0;
        let is_shown = |name: &[u8]| !hides || !is_private(name);
        self.tree.list(handle.node, place, room, is_shown, out)
    }

    pub fn make_directory(
        &mut self,
        client: usize,
        at: u64,
        path: &[u8],
        now: u64,
    ) -> Result<(), Failure> {
        let at = self.handle(client, at)?;
        may_write(at)?;
        self.check_private(at, path)?;
        let last = self.tree.walk_to_last(at.node, path)?;
        if self.tree.child(last.directory, last.name).is_some() {
            return Err(Failure::Exists);
        }
        let made = self.tree.create(last.directory, last.name, true, now);
        made.map(|_| ())
    }

    pub fn remove(
        &mut self,
        client: usize,
        at: u64,
        path: &[u8],
        kind: u64,
        now: u64,
    ) -> Result<(), Failure> {
        let at = self.handle(client, at)?;
        may_write(at)?;
        self.check_private(at, path)?;
        let last = self.tree.walk_to_last(at.node, path)?;
        let found = self.tree.child(last.directory, last.name);
        let found = found.ok_or(Failure::NotFound)?;
        let is_directory = self.tree.node(found).is_directory();
        match kind {
            node::FILE if is_directory => return Err(Failure::IsDirectory),
            node::FILE if last.must_be_directory => return Err(Failure::NotDirectory),
            node::DIRECTORY | node::UNUSED_DIRECTORY if !is_directory => {
                return Err(Failure::NotDirectory);
            }
            node::UNUSED_DIRECTORY if self.tree.is_open(found) => return Err(Failure::NotAllowed),
            node::FILE | node::DIRECTORY | node::UNUSED_DIRECTORY => {}
            _ => return Err(Failure::BadArgument),
        }
        self.tree.remove(found, now)
    }

    pub fn rename(
        &mut self,
        client: usize,
        (from, old): (u64, &[u8]),
        (to, new): (u64, &[u8]),
        now: u64,
    ) -> Result<(), Failure> {
        let (from, to) = (self.handle(client, from)?, self.handle(client, to)?);
        may_write(from)?;
        may_write(to)?;
        // Or a program that may only write to a directory could move a file to where
        // it can read it.
        if to.rights & RIGHTS & !from.rights != 0 {
            return Err(Failure::NotAllowed);
        }
        self.check_private(from, old)?;
        self.check_private(to, new)?;
        let old = self.tree.walk_to_last(from.node, old)?;
        let new = self.tree.walk_to_last(to.node, new)?;
        let found = self.tree.child(old.directory, old.name);
        let found = found.ok_or(Failure::NotFound)?;
        let must_be_directory = old.must_be_directory || new.must_be_directory;
        if must_be_directory && !self.tree.node(found).is_directory() {
            return Err(Failure::NotDirectory);
        }
        self.tree.rename(found, &new, now)
    }
}

fn may_read(handle: Handle) -> Result<(), Failure> {
    match handle.rights & READ {
        0 => Err(Failure::NotAllowed),
        _ => Ok(()),
    }
}

fn may_write(handle: Handle) -> Result<(), Failure> {
    match handle.rights & WRITE {
        0 => Err(Failure::NotAllowed),
        _ => Ok(()),
    }
}
