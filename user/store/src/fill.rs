//! Adds files to a store and removes them, without keeping much in memory.

use crate::{FILES, File, HASHES, Hash, TREES, digits};
use ext2::{BLOCK, Block, Disk, Ext2, Problem, ROOT};
use shani::sha256;

/// How many levels of hashes the largest file has.
const LEVELS: usize = 4;

/// The name of a file until it's complete.
const NEW: &[u8] = b"new";

/// Computes the hash of a file from its blocks, one after the other.
pub struct Measure {
    /// Only its size counts.
    file: File,
    /// How many blocks of contents there were.
    count: u64,
    /// For each level of hashes the block that isn't full yet, and how many hashes that level
    /// has so far.
    levels: [(Block, u64); LEVELS],
    top: Hash,
}

impl Measure {
    pub fn new(size: u64) -> Self {
        assert!(size <= ext2::MAX_SIZE);
        Self {
            file: File {
                hash: [0; 32],
                size,
            },
            count: 0,
            levels: [([0; BLOCK], 0); LEVELS],
            top: [0; 32],
        }
    }

    /// Takes the next block, which only is smaller than the others at the end of the file.
    /// Gives `tree` each block that belongs in `trees/`, and its number there.
    pub fn add<E>(
        &mut self,
        block: &[u8],
        mut tree: impl FnMut(u64, &Block) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut hash: Hash = if block.len() == BLOCK {
            sha256(block)
        } else {
            let mut filled = [0; BLOCK];
            filled[..block.len()].copy_from_slice(block);
            sha256(&filled)
        };
        self.count += 1;
        let is_last = self.count == self.file.count(0);
        for level in 1..=self.file.top() {
            let (block, count) = &mut self.levels[level as usize - 1];
            let at = (*count % HASHES) as usize * hash.len();
            block[at..][..hash.len()].copy_from_slice(&hash);
            *count += 1;
            if !count.is_multiple_of(HASHES) && !is_last {
                return Ok(());
            }
            tree(self.file.start(level) + (*count - 1) / HASHES, block)?;
            hash = sha256(&block[..]);
            block.fill(0);
        }
        // Only the last block gets here, or the only one.
        self.top = hash;
        Ok(())
    }

    pub fn finish(self) -> File {
        // An empty file has no blocks. The format then has zeros.
        File {
            hash: self.file.hash_with(&self.top),
            ..self.file
        }
    }
}

/// A file that is on its way into the store.
pub struct Filling {
    /// The new files for the contents and for the hashes. Small files have no hashes.
    places: [Option<u32>; 2],
    measure: Measure,
    size: u64,
    written: u64,
}

impl Filling {
    /// Starts with a file of this size. There can only be one at a time.
    pub fn new<D: Disk>(disk: &mut Ext2<D>, size: u64) -> Result<Self, Problem> {
        let mut places = [None; 2];
        let has_tree = File {
            hash: [0; 32],
            size,
        }
        .top()
            > 0;
        for (place, kind) in places.iter_mut().zip([FILES, TREES]) {
            let top = directory(disk, ROOT, kind)?;
            // From one that wasn't finished.
            remove(disk, top, NEW)?;
            if kind == FILES || has_tree {
                *place = Some(disk.create(top, NEW, false, 0)?);
            }
        }
        Ok(Self {
            places,
            measure: Measure::new(size),
            size,
            written: 0,
        })
    }

    /// Adds the next part, which must have whole blocks, or go to the end of the file. At most
    /// 64 KiB at once.
    pub fn write<D: Disk>(&mut self, disk: &mut Ext2<D>, part: &[u8]) -> Result<(), Problem> {
        let end = self.written + part.len() as u64;
        if end > self.size || !part.len().is_multiple_of(BLOCK) && end != self.size {
            return Err(Problem::Damaged);
        }
        let [contents, tree] = self.places;
        if let Some(inode) = contents {
            write(disk, inode, self.written, part)?;
        }
        for block in part.chunks(BLOCK) {
            self.measure.add(block, |i, hashes| match tree {
                Some(inode) => write(disk, inode, i * BLOCK as u64, hashes),
                None => Ok(()),
            })?;
        }
        self.written = end;
        Ok(())
    }

    /// Only now others can find the file, under the hash that this returns. Fails if a part is
    /// missing.
    pub fn finish<D: Disk>(self, disk: &mut Ext2<D>) -> Result<File, Problem> {
        if self.written != self.size {
            return Err(Problem::Damaged);
        }
        let file = self.measure.finish();
        if find(disk, &file.hash)?.is_some() {
            for kind in [FILES, TREES] {
                let top = directory(disk, ROOT, kind)?;
                remove(disk, top, NEW)?;
            }
            return Ok(file);
        }
        let digits = digits(&file.hash);
        // The contents come last, because they say that both are there.
        for (kind, place) in [(TREES, self.places[1]), (FILES, self.places[0])] {
            if place.is_none() {
                continue;
            }
            let top = directory(disk, ROOT, kind)?;
            let inside = directory(disk, top, &digits[..2])?;
            let name = &digits[2..];
            // Hashes without the contents, from before it stopped in between.
            remove(disk, inside, name)?;
            disk.rename((top, NEW), (inside, name), 0)?;
        }
        Ok(file)
    }
}

/// Finds a directory or makes it.
fn directory<D: Disk>(disk: &mut Ext2<D>, inside: u32, name: &[u8]) -> Result<u32, Problem> {
    match disk.find(inside, name)? {
        Some(found) => Ok(found),
        None => disk.create(inside, name, true, 0),
    }
}

fn write<D: Disk>(disk: &mut Ext2<D>, inode: u32, at: u64, part: &[u8]) -> Result<(), Problem> {
    if part.is_empty() {
        return Ok(());
    }
    let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&part[at..][..to.len()]);
    match disk.write(inode, at, part.len(), 0, copy)? {
        count if count == part.len() => Ok(()),
        _ => Err(Problem::Full),
    }
}

/// Removes a file, if it's there.
fn remove<D: Disk>(disk: &mut Ext2<D>, directory: u32, name: &[u8]) -> Result<(), Problem> {
    if disk.find(directory, name)?.is_some() {
        let inode = disk.remove(directory, name, 0)?;
        disk.free(inode, 0)?;
    }
    Ok(())
}

/// The inode with the contents of a file, if the store has it. Its hash also counts its size.
pub fn find<D: Disk>(disk: &mut Ext2<D>, hash: &Hash) -> Result<Option<u32>, Problem> {
    let digits = digits(hash);
    let mut inside = ROOT;
    for name in [FILES, &digits[..2], &digits[2..]] {
        match disk.find(inside, name)? {
            Some(found) => inside = found,
            None => return Ok(None),
        }
    }
    Ok(Some(inside))
}

/// Removes all files but those that `keeps` wants, and what was never finished.
pub fn sweep<D: Disk>(
    disk: &mut Ext2<D>,
    mut keeps: impl FnMut(&Hash) -> bool,
) -> Result<(), Problem> {
    // The contents say that both are there, so they go first.
    for kind in [FILES, TREES] {
        let Some(top) = disk.find(ROOT, kind)? else {
            continue;
        };
        remove(disk, top, NEW)?;
        let (mut place, mut name) = (0, [0; 255]);
        while let Some((directory, length)) = disk.next_entry(top, &mut place, &mut name)? {
            let start = match name[..length] {
                [a, b] => [a, b],
                _ => continue,
            };
            let (mut place, mut name) = (0, [0; 255]);
            while let Some((_, length)) = disk.next_entry(directory, &mut place, &mut name)? {
                let name = &name[..length];
                let hash = read(&start, name);
                if hash.is_none_or(|hash| !keeps(&hash)) {
                    remove(disk, directory, name)?;
                }
            }
        }
    }
    Ok(())
}

/// The hash in the names of a directory and a file in there.
fn read(directory: &[u8; 2], name: &[u8]) -> Option<Hash> {
    let mut digits = [0; 64];
    digits[..2].copy_from_slice(directory);
    digits.get_mut(2..2 + name.len())?.copy_from_slice(name);
    crate::list::parse_hash(&digits)
}
