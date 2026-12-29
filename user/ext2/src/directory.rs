//! Directories, and the names in them.

use crate::{
    BLOCK, Block, DIRECTORY_MODE, Disk, Ext2, FILE_MODE, HAS_INDEX, Inode, Problem, Result, Type,
    cache::{Kind, Order},
    get16, get32, put16, put32,
};

/// Before each name: the inode, the size of the whole entry, how long the name is, and
/// what it is.
const HEADER: usize = 8;

const fn room_for(name: usize) -> usize {
    (HEADER + name).next_multiple_of(4)
}

/// A name in a directory. This is all that the name itself says about it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    pub inode: u32,
    /// Where it is in its block.
    at: usize,
    size: usize,
    name: usize,
}

impl Entry {
    fn name<'b>(&self, block: &'b Block) -> &'b [u8] {
        &block[self.at + HEADER..][..self.name]
    }
}

/// The entries of one block of a directory, or a problem at the end. Includes unused
/// ones, which have no inode.
fn entries(block: &Block) -> impl Iterator<Item = Result<Entry>> {
    let mut at = 0;
    core::iter::from_fn(move || {
        if at >= BLOCK {
            return None;
        }
        let entry = Entry {
            inode: get32(block, at),
            at,
            size: usize::from(get16(block, at + 4)),
            name: usize::from(block[at + 6]),
        };
        let makes_sense = entry.size >= room_for(entry.name)
            && entry.size.is_multiple_of(4)
            && entry.size <= BLOCK - at;
        if !makes_sense {
            at = BLOCK;
            return Some(Err(Problem::Damaged));
        }
        at += entry.size;
        // Room for a header, for the next time.
        if at < BLOCK && BLOCK - at < HEADER {
            at = BLOCK;
        }
        Some(Ok(entry))
    })
}

fn put(block: &mut Block, at: usize, size: usize, inode: u32, name: &[u8], kind: Type) {
    put32(block, at, inode);
    put16(block, at + 4, size as u16);
    block[at + 6] = name.len() as u8;
    block[at + 7] = type_number(kind);
    block[at + HEADER..][..name.len()].copy_from_slice(name);
}

const fn type_number(kind: Type) -> u8 {
    match kind {
        Type::File => 1,
        Type::Directory => 2,
        Type::Other => 0,
    }
}

/// The first block of a new directory.
pub(crate) fn first_block(block: &mut Block, itself: u32, parent: u32) {
    put(block, 0, 12, itself, b".", Type::Directory);
    put(block, 12, BLOCK - 12, parent, b"..", Type::Directory);
}

impl<D: Disk> Ext2<'_, D> {
    fn directory(&mut self, number: u32) -> Result<Inode> {
        let inode = self.inode(number)?;
        let makes_sense = inode.kind() == Type::Directory
            && inode.is_supported()
            && inode.size.is_multiple_of(BLOCK as u64)
            && inode.size <= u32::MAX.into();
        makes_sense.then_some(inode).ok_or(Problem::Damaged)
    }

    /// Looks at every block of a directory until `f` finds something.
    fn find_block<T>(
        &mut self,
        directory: &Inode,
        mut f: impl FnMut(&Block) -> Result<Option<T>>,
    ) -> Result<Option<(u32, T)>> {
        for index in 0..directory.size / BLOCK as u64 {
            let block = self.block_of(directory, index)?;
            if block == 0 {
                continue;
            }
            if let Some(found) = f(self.cache.read(block)?)? {
                return Ok(Some((block, found)));
            }
        }
        Ok(None)
    }

    fn find_entry(&mut self, directory: &Inode, name: &[u8]) -> Result<Option<(u32, Entry)>> {
        self.find_block(directory, |block| {
            for entry in entries(block) {
                let entry = entry?;
                if entry.inode != 0 && entry.name(block) == name {
                    return Ok(Some(entry));
                }
            }
            Ok(None)
        })
    }

    /// The inode with a name in a directory.
    pub fn find(&mut self, directory: u32, name: &[u8]) -> Result<Option<u32>> {
        let directory = self.directory(directory)?;
        let found = self.find_entry(&directory, name)?;
        Ok(found.map(|(_, entry)| entry.inode))
    }

    /// The entry with some position in a directory, and its name. Those that aren't in
    /// use count, too. The first two are the directory itself and its parent.
    ///
    /// `place` starts at 0, and moves on to the next entry.
    pub fn next_entry(
        &mut self,
        number: u32,
        place: &mut u64,
        name: &mut [u8; 255],
    ) -> Result<Option<(u32, usize)>> {
        let directory = self.directory(number)?;
        while *place < directory.size {
            let (index, start) = (*place / BLOCK as u64, (*place % BLOCK as u64) as usize);
            let block = self.block_of(&directory, index)?;
            if block != 0 {
                let block = self.cache.read(block)?;
                for entry in entries(block) {
                    let entry = entry?;
                    if entry.at < start || entry.inode == 0 {
                        continue;
                    }
                    let text = entry.name(block);
                    if text == b"." || text == b".." {
                        continue;
                    }
                    name[..text.len()].copy_from_slice(text);
                    *place = index * BLOCK as u64 + (entry.at + entry.size) as u64;
                    return Ok(Some((entry.inode, text.len())));
                }
            }
            *place = (index + 1) * BLOCK as u64;
        }
        Ok(None)
    }

    /// Makes sure that a directory has room for a name.
    fn make_room(&mut self, number: u32, name: usize, seconds: u32) -> Result<()> {
        let directory = self.directory(number)?;
        if self.find_room(&directory, name)?.is_some() {
            return Ok(());
        }
        self.run(Order::Grow, |fs| fs.extend(number, directory, seconds))
    }

    /// Finds an entry with enough unused room. Returns how much of it is used.
    fn find_room(
        &mut self,
        directory: &Inode,
        name: usize,
    ) -> Result<Option<(u32, (Entry, usize))>> {
        self.find_block(directory, |block| {
            for entry in entries(block) {
                let entry = entry?;
                let used = match entry.inode {
                    0 => 0,
                    _ => room_for(entry.name),
                };
                if entry.size - used >= room_for(name) {
                    return Ok(Some((entry, used)));
                }
            }
            Ok(None)
        })
    }

    /// Adds an empty block to a directory.
    fn extend(&mut self, number: u32, mut directory: Inode, seconds: u32) -> Result<()> {
        let end = directory.size + BLOCK as u64;
        // Linux doesn't allow more either.
        if end >> 31 != 0 {
            return Err(Problem::Full);
        }
        let index = directory.size / BLOCK as u64;
        let (block, _) = self.make_block_of(&mut directory, index)?;
        let data = self.cache.change(block, Kind::Data)?;
        data.fill(0);
        put16(data, 4, BLOCK as u16);
        directory.size = end;
        directory.flags &= !HAS_INDEX;
        self.put_inode(number, &directory, seconds)
    }

    /// Adds a name where [`Self::make_room`] made sure that there is room.
    fn insert(
        &mut self,
        number: u32,
        name: &[u8],
        (inode, kind): (u32, Type),
        seconds: u32,
    ) -> Result<()> {
        let mut directory = self.directory(number)?;
        let room = self.find_room(&directory, name.len())?;
        let (block, (entry, used)) = room.ok_or(Problem::Damaged)?;
        let data = self.cache.change(block, Kind::Directory)?;
        if used > 0 {
            put16(data, entry.at + 4, used as u16);
        }
        let (at, size) = (entry.at + used, entry.size - used);
        put(data, at, size, inode, name, kind);
        directory.flags &= !HAS_INDEX;
        self.put_inode(number, &directory, seconds)
    }

    /// Takes a name out of a directory.
    fn delete(&mut self, number: u32, name: &[u8], seconds: u32) -> Result<u32> {
        let mut directory = self.directory(number)?;
        let found = self.find_entry(&directory, name)?;
        let (block, entry) = found.ok_or(Problem::Damaged)?;
        let before = entries(self.cache.read(block)?)
            .flatten()
            .take_while(|other| other.at < entry.at)
            .last();
        let data = self.cache.change(block, Kind::Directory)?;
        match before {
            // The one before gets the room.
            Some(before) => put16(data, before.at + 4, (before.size + entry.size) as u16),
            None => put32(data, entry.at, 0),
        }
        directory.flags &= !HAS_INDEX;
        self.put_inode(number, &directory, seconds)?;
        Ok(entry.inode)
    }

    fn add_links(&mut self, number: u32, change: i16, seconds: u32) -> Result<()> {
        let mut inode = self.inode(number)?;
        let links = inode.links.checked_add_signed(change);
        // Linux doesn't allow more.
        inode.links = links.filter(|l| *l <= 32_000).ok_or(Problem::Full)?;
        self.put_inode(number, &inode, seconds)
    }

    /// Makes an empty file or directory, and returns its inode. The name must be new.
    pub fn create(
        &mut self,
        directory: u32,
        name: &[u8],
        is_directory: bool,
        seconds: u32,
    ) -> Result<u32> {
        assert!((1..=255).contains(&name.len()));
        self.make_room(directory, name.len(), seconds)?;
        self.run(Order::Grow, |fs| {
            fs.make(directory, name, is_directory, seconds)
        })
    }

    fn make(&mut self, parent: u32, name: &[u8], is_directory: bool, seconds: u32) -> Result<u32> {
        let number = self.allocate_inode(is_directory)?;
        let (block, at) = self.find_inode(number)?;
        let size = self.inode_size;
        let time = self.time(seconds);
        let raw = &mut self.cache.change(block, Kind::Inode)?[at..at + size];
        raw.fill(0);
        put32(raw, 8, time);
        if size > 128 {
            // How much of the second half has a meaning.
            put16(raw, 128, 32);
            put32(raw, 144, time);
        }
        let mut inode = Inode::new(match is_directory {
            true => DIRECTORY_MODE,
            false => FILE_MODE,
        });
        if is_directory {
            let (block, _) = self.make_block_of(&mut inode, 0)?;
            first_block(self.cache.change(block, Kind::Data)?, number, parent);
            inode.size = BLOCK as u64;
            inode.links = 2;
            self.add_links(parent, 1, seconds)?;
        }
        self.put_inode(number, &inode, seconds)?;
        self.insert(parent, name, (number, inode.kind()), seconds)?;
        Ok(number)
    }

    fn is_empty(&mut self, number: u32) -> Result<bool> {
        let next = self.next_entry(number, &mut 0, &mut [0; 255])?;
        Ok(next.is_none())
    }

    /// Takes away the name of a file or an empty directory, and returns its inode. If
    /// that was its last name, call [`Self::free`] when nobody uses it any more.
    pub fn remove(&mut self, directory: u32, name: &[u8], seconds: u32) -> Result<u32> {
        let inode = self.directory(directory)?;
        let found = self.find_entry(&inode, name)?;
        let number = found.ok_or(Problem::Damaged)?.1.inode;
        let is_directory = self.inode(number)?.kind() == Type::Directory;
        if is_directory && !self.is_empty(number)? {
            return Err(Problem::NotEmpty);
        }
        self.run(Order::Shrink, |fs| {
            fs.delete(directory, name, seconds)?;
            fs.lose_name(number, is_directory, directory, seconds)?;
            Ok(number)
        })
    }

    fn lose_name(
        &mut self,
        number: u32,
        is_directory: bool,
        parent: u32,
        seconds: u32,
    ) -> Result<()> {
        if is_directory {
            // It also had a link from itself, and the parent had one from it.
            self.add_links(number, -2, seconds)?;
            self.add_links(parent, -1, seconds)?;
        } else {
            self.add_links(number, -1, seconds)?;
        }
        match self.inode(number)?.links {
            0 => self.lose_last_name(number, seconds),
            _ => Ok(()),
        }
    }

    /// Moves something. If the new name exists, it must be of the same type, and an
    /// empty directory. Returns the inode that had the name, for [`Self::free`].
    ///
    /// Without a journal, it can have both names if the computer stops in the middle. Doing
    /// it again then finishes it.
    pub fn rename(
        &mut self,
        (from, old): (u32, &[u8]),
        (to, new): (u32, &[u8]),
        seconds: u32,
    ) -> Result<Option<u32>> {
        let directory = self.directory(from)?;
        let found = self.find_entry(&directory, old)?;
        let number = found.ok_or(Problem::Damaged)?.1.inode;
        let kind = self.inode(number)?.kind();
        let is_directory = kind == Type::Directory;
        let directory = self.directory(to)?;
        let replaced = self.find_entry(&directory, new)?;
        if is_directory && replaced.is_some_and(|(_, entry)| entry.inode == number) {
            if (from, old) != (to, new) {
                self.run(Order::Shrink, |fs| {
                    fs.leave_old_place(from, old, (number, true), to, seconds)
                })?;
            }
            return Ok(None);
        }
        if let Some((_, entry)) = replaced
            && is_directory
            && !self.is_empty(entry.inode)?
        {
            return Err(Problem::NotEmpty);
        }
        if replaced.is_none() {
            self.make_room(to, new.len(), seconds)?;
        }

        let add = |fs: &mut Self| {
            fs.add_links(number, 1, seconds)?;
            match replaced {
                Some((block, entry)) => {
                    put32(fs.cache.change(block, Kind::Directory)?, entry.at, number);
                    Ok(())
                }
                None => fs.insert(to, new, (number, kind), seconds),
            }
        };

        let replaced = replaced.map(|(_, entry)| entry.inode);
        let take = |fs: &mut Self| {
            fs.leave_old_place(from, old, (number, is_directory), to, seconds)?;
            match replaced {
                Some(replaced) => fs.lose_name(replaced, is_directory, to, seconds),
                None => Ok(()),
            }
        };
        if self.has_journal() {
            self.run(Order::Grow, |fs| add(fs).and_then(|()| take(fs)))?;
        } else {
            self.run(Order::Grow, add)?;
            self.run(Order::Shrink, take)?;
        }
        Ok(replaced)
    }

    fn leave_old_place(
        &mut self,
        from: u32,
        old: &[u8],
        (number, is_directory): (u32, bool),
        to: u32,
        seconds: u32,
    ) -> Result<()> {
        self.delete(from, old, seconds)?;
        self.add_links(number, -1, seconds)?;
        if !is_directory || from == to {
            return Ok(());
        }
        let inode = self.directory(number)?;
        let (block, entry) = self.find_entry(&inode, b"..")?.ok_or(Problem::Damaged)?;
        put32(self.cache.change(block, Kind::Directory)?, entry.at, to);
        self.add_links(to, 1, seconds)?;
        self.add_links(from, -1, seconds)
    }
}
