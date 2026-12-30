//! The partition that the bootloader reads, which has a FAT32 file system.
//!
//! This never changes what the bootloader could need. New files go where nothing is, and
//! nothing leads to them until [`Boot::switch`], which writes only one sector. So the
//! computer always starts either with everything from before or with everything new. What
//! isn't needed any more is free after that.
//!
//! It can't do more than that: files never change, and names are ASCII.

use ext2::{BLOCK, Block, Broken, Disk};

const SECTOR: usize = 512;
/// How large an entry of a directory is.
const ENTRY: usize = 32;
/// How many letters of a long name an entry has.
const LETTERS: usize = 13;
const LAST_CLUSTER: u32 = 0x0fff_fff8;
const MASK: u32 = 0x0fff_ffff;

const DIRECTORY: u8 = 0x10;
const VOLUME: u8 = 0x08;
const LONG_NAME: u8 = 0x0f;
const REMOVED: u8 = 0xe5;

/// The largest partition has so many clusters. One of 1 GB has about 262,000.
pub const MAX_CLUSTERS: usize = 1 << 19;
/// A bit for each of them.
pub type Used = [u8; MAX_CLUSTERS / 8];

/// How long a name can be.
pub const MAX_NAME: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Broken,
    /// It makes no sense, or isn't what `cargo xtask` makes.
    Damaged,
    Full,
}

impl From<Broken> for Problem {
    fn from(_: Broken) -> Self {
        Self::Broken
    }
}

type Result<T> = core::result::Result<T, Problem>;

/// A file or directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    /// 0 if it's empty.
    pub cluster: u32,
    pub size: u32,
    pub is_directory: bool,
}

#[derive(Clone, Copy)]
struct Slot {
    number: u32,
    is_used: bool,
    is_changed: bool,
    last_use: u64,
    data: Block,
}

/// Room for blocks of the disk. The tables are in two places, so there is more than one.
pub struct Cache([Slot; 6]);

impl Cache {
    pub const EMPTY: Self = Self(
        [Slot {
            number: 0,
            is_used: false,
            is_changed: false,
            last_use: 0,
            data: [0; BLOCK],
        }; 6],
    );
}

pub struct Boot<'a, D> {
    disk: D,
    cache: &'a mut Cache,
    uses: u64,
    /// Both in sectors.
    table: u32,
    table_size: u32,
    /// Where cluster 2 is, and how many sectors each has.
    data: u32,
    cluster_size: u32,
    /// The first number that no cluster has.
    end: u32,
    root: u32,
}

impl<'a, D: Disk> Boot<'a, D> {
    /// The disk is only this partition.
    pub fn open(mut disk: D, cache: &'a mut Cache) -> Result<Self> {
        for slot in &mut cache.0 {
            (slot.is_used, slot.is_changed, slot.last_use) = (false, false, 0);
        }
        let mut first = [0; BLOCK];
        disk.read(0, &mut first)?;
        let reserved = u32::from(get16(&first, 14));
        let (tables, table_size) = (first[16], get32(&first, 36));
        let (sectors, root) = (get32(&first, 32), get32(&first, 44));
        let cluster_size = u32::from(first[13]);
        let data = table_size
            .checked_mul(2)
            .and_then(|size| size.checked_add(reserved))
            .ok_or(Problem::Damaged)?;
        let fits = get16(&first, 510) == 0xaa55
            && get16(&first, 11) == SECTOR as u16
            && tables == 2
            // Otherwise it's an older kind.
            && get16(&first, 17) == 0
            && get16(&first, 22) == 0
            // Both tables count, and are the same.
            && get16(&first, 40) & 0x80 == 0
            && reserved > 0
            && cluster_size.is_power_of_two()
            && data < sectors;
        if !fits {
            return Err(Problem::Damaged);
        }
        let end = 2 + (sectors - data) / cluster_size;
        if end as usize > MAX_CLUSTERS || end > table_size * (SECTOR as u32 / 4) {
            return Err(Problem::Damaged);
        }
        let boot = Self {
            disk,
            cache,
            uses: 0,
            table: reserved,
            table_size,
            data,
            cluster_size,
            end,
            root,
        };
        boot.check(root)?;
        Ok(boot)
    }

    pub fn disk(&mut self) -> &mut D {
        &mut self.disk
    }

    pub fn root(&self) -> Node {
        Node {
            cluster: self.root,
            size: 0,
            is_directory: true,
        }
    }

    fn check(&self, cluster: u32) -> Result<u32> {
        match (2..self.end).contains(&cluster) {
            true => Ok(cluster),
            false => Err(Problem::Damaged),
        }
    }

    fn slot(&mut self, block: u32, read: bool) -> Result<&mut Slot> {
        self.uses += 1;
        let slots = self.cache.0.iter();
        let found = slots
            .clone()
            .position(|slot| slot.is_used && slot.number == block);
        let i = match found {
            Some(i) => i,
            None => {
                let oldest = slots.enumerate().min_by_key(|(_, slot)| slot.last_use);
                let (i, _) = oldest.expect("there are some");
                let slot = &mut self.cache.0[i];
                if slot.is_changed {
                    self.disk.write(slot.number, &slot.data)?;
                    slot.is_changed = false;
                }
                slot.is_used = false;
                if read {
                    self.disk.read(block, &mut slot.data)?;
                }
                (slot.number, slot.is_used) = (block, true);
                i
            }
        };
        let slot = &mut self.cache.0[i];
        slot.last_use = self.uses;
        Ok(slot)
    }

    fn sector(&mut self, sector: u32) -> Result<&[u8]> {
        let (block, at) = place(sector);
        Ok(&self.slot(block, true)?.data[at..at + SECTOR])
    }

    fn change(&mut self, sector: u32) -> Result<&mut [u8]> {
        let (block, at) = place(sector);
        let slot = self.slot(block, true)?;
        slot.is_changed = true;
        Ok(&mut slot.data[at..at + SECTOR])
    }

    /// Makes sure that everything written so far stays.
    fn flush(&mut self) -> Result<()> {
        for slot in &mut self.cache.0 {
            if slot.is_changed {
                self.disk.write(slot.number, &slot.data)?;
                slot.is_changed = false;
            }
        }
        Ok(self.disk.flush()?)
    }

    fn first_sector(&self, cluster: u32) -> u32 {
        self.data + (cluster - 2) * self.cluster_size
    }

    /// The cluster after this one in a file.
    fn next(&mut self, cluster: u32) -> Result<Option<u32>> {
        let (sector, at) = (cluster / 128, cluster as usize % 128 * 4);
        let next = get32(self.sector(self.table + sector)?, at) & MASK;
        match next {
            LAST_CLUSTER.. => Ok(None),
            next => self.check(next).map(Some),
        }
    }

    fn set_next(&mut self, cluster: u32, next: u32) -> Result<()> {
        let (sector, at) = (cluster / 128, cluster as usize % 128 * 4);
        for table in [self.table, self.table + self.table_size] {
            let entries = self.change(table + sector)?;
            let kept = get32(entries, at) & !MASK;
            put32(entries, at, kept | next);
        }
        Ok(())
    }

    /// Calls `f` with each sector of a file or directory, in order, until it returns false.
    fn sectors(&mut self, node: Node, mut f: impl FnMut(u32, &[u8]) -> Result<bool>) -> Result<()> {
        let mut left = match node.is_directory {
            // Those don't say how large they are.
            true => 1 << 21,
            false => node.size as usize,
        };
        if left == 0 {
            return Ok(());
        }
        let mut cluster = self.check(node.cluster)?;
        loop {
            for i in 0..self.cluster_size {
                let sector = self.first_sector(cluster) + i;
                let count = left.min(SECTOR);
                if !f(sector, &self.sector(sector)?[..count])? {
                    return Ok(());
                }
                left -= count;
                if left == 0 {
                    // A directory this large isn't one.
                    return match node.is_directory {
                        true => Err(Problem::Damaged),
                        false => Ok(()),
                    };
                }
            }
            match self.next(cluster)? {
                Some(next) => cluster = next,
                None if node.is_directory => return Ok(()),
                // It should have been longer.
                None => return Err(Problem::Damaged),
            }
        }
    }

    /// Calls `f` with each part of a file, in order.
    pub fn read(&mut self, file: Node, mut f: impl FnMut(&[u8])) -> Result<()> {
        self.sectors(file, |_, part| {
            f(part);
            Ok(true)
        })
    }

    /// Reads a whole file that is text. Fails if it doesn't fit.
    pub fn read_text<'t>(&mut self, file: Node, to: &'t mut [u8]) -> Result<&'t str> {
        let size = file.size as usize;
        if file.is_directory || size > to.len() {
            return Err(Problem::Damaged);
        }
        let mut at = 0;
        self.read(file, |part| {
            to[at..][..part.len()].copy_from_slice(part);
            at += part.len();
        })?;
        str::from_utf8(&to[..size]).map_err(|_| Problem::Damaged)
    }

    /// Calls `f` with everything in a directory, and where the entry for it is, until it
    /// returns false. The name of something that this can't read is empty.
    fn entries(
        &mut self,
        directory: Node,
        mut f: impl FnMut(&[u8], Node, (u32, usize)) -> bool,
    ) -> Result<()> {
        let mut name = LongName::EMPTY;
        self.sectors(directory, |sector, entries| {
            for (i, entry) in entries.chunks_exact(ENTRY).enumerate() {
                match (entry[0], entry[11]) {
                    (0, _) => return Ok(false),
                    (REMOVED, _) => name = LongName::EMPTY,
                    (_, LONG_NAME) => name.add(entry),
                    (_, kind) if kind & VOLUME != 0 => name = LongName::EMPTY,
                    (first, kind) => {
                        let node = Node {
                            cluster: u32::from(get16(entry, 20)) << 16
                                | u32::from(get16(entry, 26)),
                            size: get32(entry, 28),
                            is_directory: kind & DIRECTORY != 0,
                        };
                        let mut short = [0; 12];
                        let shown = match name.finish(entry) {
                            Some(long) => long,
                            None => short_name(entry, &mut short),
                        };
                        // Its own entry, and that of the directory around it.
                        if first != b'.' && !f(shown, node, (sector, i * ENTRY)) {
                            return Ok(false);
                        }
                        name = LongName::EMPTY;
                    }
                }
            }
            Ok(true)
        })
    }

    fn find_place(
        &mut self,
        directory: Node,
        wanted: &str,
    ) -> Result<Option<(Node, (u32, usize))>> {
        let mut found = None;
        self.entries(directory, |name, node, place| {
            if name.eq_ignore_ascii_case(wanted.as_bytes()) {
                found = Some((node, place));
            }
            found.is_none()
        })?;
        Ok(found)
    }

    pub fn find(&mut self, directory: Node, name: &str) -> Result<Option<Node>> {
        Ok(self.find_place(directory, name)?.map(|(node, _)| node))
    }

    /// Calls `f` with the name of everything in a directory.
    pub fn list(&mut self, directory: Node, mut f: impl FnMut(&str, Node)) -> Result<()> {
        self.entries(directory, |name, node, _| {
            if let Ok(name) = str::from_utf8(name) {
                f(name, node);
            }
            true
        })
    }

    /// Notes which clusters belong to something. What stopped in the middle left some that
    /// don't, and those are free.
    pub fn note_used(&mut self, used: &mut Used) -> Result<()> {
        used.fill(0);
        self.note(self.root(), used, 0)
    }

    fn note(&mut self, node: Node, used: &mut Used, depth: usize) -> Result<()> {
        if depth > 4 {
            return Err(Problem::Damaged);
        }
        let mut next = match node.cluster {
            0 => None,
            cluster => Some(self.check(cluster)?),
        };
        while let Some(cluster) = next {
            let (byte, bit) = (cluster as usize / 8, 1 << (cluster % 8));
            if used[byte] & bit != 0 {
                // Two files have it, or it's a circle.
                return Err(Problem::Damaged);
            }
            used[byte] |= bit;
            next = self.next(cluster)?;
        }
        if !node.is_directory {
            return Ok(());
        }
        // The one after the last that was done.
        for i in 0.. {
            let (mut at, mut found) = (0, None);
            self.entries(node, |_, node, _| {
                if at == i {
                    found = Some(node);
                }
                at += 1;
                found.is_none()
            })?;
            match found {
                Some(found) => self.note(found, used, depth + 1)?,
                None => break,
            }
        }
        Ok(())
    }

    /// Writes a new file, or the contents of a directory. `fill` gets the parts in order, and
    /// how many bytes come before each. Nothing leads there yet.
    pub fn write<E: From<Problem>>(
        &mut self,
        used: &mut Used,
        size: u32,
        is_directory: bool,
        mut fill: impl FnMut(usize, &mut [u8]) -> core::result::Result<(), E>,
    ) -> core::result::Result<Node, E> {
        let cluster_bytes = self.cluster_size as usize * SECTOR;
        let size = size as usize;
        let mut node = Node {
            cluster: 0,
            size: if is_directory { 0 } else { size as u32 },
            is_directory,
        };
        let mut last = None;
        let mut look_at = 2;
        for start in (0..size).step_by(cluster_bytes) {
            let mut free = look_at..self.end;
            let cluster = free.find(|c| used[*c as usize / 8] & 1 << (c % 8) == 0);
            let cluster = cluster.ok_or(Problem::Full)?;
            used[cluster as usize / 8] |= 1 << (cluster % 8);
            look_at = cluster + 1;
            self.set_next(cluster, MASK)?;
            match last.replace(cluster) {
                None => node.cluster = cluster,
                Some(last) => self.set_next(last, cluster)?,
            }
            for i in 0..self.cluster_size {
                let at = start + i as usize * SECTOR;
                let sector = self.first_sector(cluster) + i;
                let to = self.change(sector)?;
                to.fill(0);
                if at < size {
                    fill(at, &mut to[..(size - at).min(SECTOR)])?;
                }
            }
        }
        Ok(node)
    }

    /// Writes a new directory, which will be in `parent`.
    pub fn write_directory(
        &mut self,
        used: &mut Used,
        contents: &mut Contents,
        parent: Node,
    ) -> Result<Node> {
        let parent = match parent.cluster {
            cluster if cluster == self.root => 0,
            cluster => cluster,
        };
        // It has an entry for itself, but nobody knows where that will be before it's written.
        put(&mut contents.data[..ENTRY], b".          ", 0);
        put(&mut contents.data[ENTRY..], b"..         ", parent);
        let size = contents.length as u32;
        let node = self.write(used, size, true, |at, to| {
            to.copy_from_slice(&contents.data[at..][..to.len()]);
            Ok::<_, Problem>(())
        })?;
        let first = self.first_sector(node.cluster);
        put(
            &mut self.change(first)?[..ENTRY],
            b".          ",
            node.cluster,
        );
        Ok(node)
    }

    /// Puts all these in place of what has the same names at the top, at once. The changes
    /// before this are on the disk then, too.
    pub fn switch(&mut self, new: &[(&str, Node)]) -> Result<()> {
        let mut sector = None;
        let mut places = [0; 8];
        for ((name, new), place) in new.iter().zip(&mut places) {
            let found = self.find_place(self.root(), name)?;
            let (old, (found, at)) = found.ok_or(Problem::Damaged)?;
            // A disk writes a sector completely or not at all, but promises nothing for two.
            if old.is_directory != new.is_directory || *sector.get_or_insert(found) != found {
                return Err(Problem::Damaged);
            }
            *place = at;
        }
        assert!(new.len() <= places.len());
        let Some(sector) = sector else {
            return Ok(());
        };
        self.forget_free_count()?;
        self.flush()?;
        let entries = self.change(sector)?;
        for ((_, node), at) in new.iter().zip(places) {
            point(&mut entries[at..], node.cluster);
            put32(entries, at + 28, node.size);
        }
        self.flush()
    }

    /// Others can count for themselves how much is free.
    fn forget_free_count(&mut self) -> Result<()> {
        const START: u32 = 0x4161_5252;
        let sector = u32::from(get16(self.sector(0)?, 48));
        if sector == 0 || sector >= self.table || get32(self.sector(sector)?, 0) != START {
            return Ok(());
        }
        let about = self.change(sector)?;
        put32(about, 488, u32::MAX);
        put32(about, 492, u32::MAX);
        Ok(())
    }

    /// Marks as free what nothing leads to any more, for other systems that look at this
    /// disk. Tells the directories in `parent` where that is now.
    pub fn tidy(&mut self, used: &mut Used, parent: Node) -> Result<()> {
        self.note_used(used)?;
        for cluster in 2..self.end {
            let (sector, at) = (cluster / 128, cluster as usize % 128 * 4);
            let is_used = used[cluster as usize / 8] & 1 << (cluster % 8) != 0;
            if !is_used && get32(self.sector(self.table + sector)?, at) & MASK != 0 {
                self.set_next(cluster, 0)?;
            }
        }
        let mut inside = [None; 16];
        let mut places = inside.iter_mut();
        self.entries(parent, |_, node, _| {
            if node.is_directory
                && let Some(place) = places.next()
            {
                *place = Some(node);
            }
            true
        })?;
        for node in inside.into_iter().flatten() {
            let sector = self.first_sector(self.check(node.cluster)?);
            if self.sector(sector)?[ENTRY..].starts_with(b"..  ") {
                point(&mut self.change(sector)?[ENTRY..], parent.cluster);
            }
        }
        self.flush()
    }
}

/// What a new directory has in it. Clear it before the first use.
pub struct Contents {
    /// Starts with room for the two entries that every directory has.
    length: usize,
    count: u32,
    data: [u8; 32 << 10],
}

impl Contents {
    /// All of this is zero, so that it takes no space in a program.
    pub const EMPTY: Self = Self {
        length: 0,
        count: 0,
        data: [0; 32 << 10],
    };

    pub fn clear(&mut self) {
        self.length = 2 * ENTRY;
        self.count = 0;
        self.data.fill(0);
    }

    pub fn add(&mut self, name: &str, node: Node) -> Result<()> {
        if !is_name(name) {
            return Err(Problem::Damaged);
        }
        let long = name.len().div_ceil(LETTERS);
        let entries = self.data[self.length..].chunks_exact_mut(ENTRY);
        // Another entry with zeros ends the directory.
        if entries.len() < long + 2 {
            return Err(Problem::Full);
        }
        self.length += (long + 1) * ENTRY;
        // Nobody uses the short names, but they have to be different.
        self.count += 1;
        let mut short = *b"        MNX";
        let mut number = self.count;
        for digit in short[..8].iter_mut().rev() {
            *digit = b'0' + (number % 10) as u8;
            number /= 10;
        }
        let sum = checksum(&short);
        // The parts of the name are in reverse.
        for (entry, i) in entries.zip((0..=long).rev()) {
            let Some(i) = i.checked_sub(1) else {
                put(entry, &short, node.cluster);
                entry[11] = if node.is_directory { DIRECTORY } else { 0x20 };
                put32(entry, 28, node.size);
                break;
            };
            entry[0] = (i + 1) as u8 | if i + 1 == long { 0x40 } else { 0 };
            (entry[11], entry[13]) = (LONG_NAME, sum);
            let mut letters = name.as_bytes()[i * LETTERS..].iter();
            let mut is_over = false;
            for at in letter_places() {
                let letter = match letters.next() {
                    Some(letter) => u16::from(*letter),
                    None if !is_over => {
                        is_over = true;
                        0
                    }
                    None => 0xffff,
                };
                entry[at..at + 2].copy_from_slice(&letter.to_le_bytes());
            }
        }
        Ok(())
    }
}

/// Whether this can be the name of a file here. Nothing in it means anything to the
/// bootloader's menu.
pub fn is_name(name: &str) -> bool {
    let fits = |c: u8| c.is_ascii_alphanumeric() || b"._-".contains(&c);
    (1..=MAX_NAME).contains(&name.len()) && !name.starts_with('.') && name.bytes().all(fits)
}

/// Where an entry has the letters of a long name.
fn letter_places() -> impl Iterator<Item = usize> {
    let ranges = [1..11, 14..26, 28..32];
    ranges.into_iter().flat_map(|range| range.step_by(2))
}

fn checksum(short: &[u8]) -> u8 {
    let add = |sum: u8, c: &u8| sum.rotate_right(1).wrapping_add(*c);
    short[..11].iter().fold(0, add)
}

/// A name in several entries before the one that it's for.
struct LongName {
    letters: [u8; MAX_NAME + LETTERS],
    /// Which part comes next, or 0 if it isn't one.
    next: usize,
    sum: u8,
    is_plain: bool,
}

impl LongName {
    const EMPTY: Self = Self {
        letters: [0; MAX_NAME + LETTERS],
        next: usize::MAX,
        sum: 0,
        is_plain: true,
    };

    fn add(&mut self, entry: &[u8]) {
        let number = usize::from(entry[0] & 0x1f);
        if entry[0] & 0x40 != 0 {
            *self = Self {
                next: number,
                sum: entry[13],
                ..Self::EMPTY
            };
        }
        let start = number.wrapping_sub(1).wrapping_mul(LETTERS);
        let to = self.letters.get_mut(start..start.wrapping_add(LETTERS));
        match to {
            Some(to) if number == self.next && entry[13] == self.sum => {
                for (to, at) in to.iter_mut().zip(letter_places()) {
                    *to = match get16(entry, at) {
                        0 | 0xffff => 0,
                        letter @ 1..0x80 => letter as u8,
                        _ => {
                            self.is_plain = false;
                            b'?'
                        }
                    };
                }
                self.next = number - 1;
            }
            _ => self.next = usize::MAX,
        }
    }

    /// The name, if it's complete and belongs to this entry. It's empty if it has other
    /// letters.
    fn finish(&self, entry: &[u8]) -> Option<&[u8]> {
        if self.next != 0 || checksum(entry) != self.sum {
            return None;
        }
        let end = self.letters.iter().position(|c| *c == 0);
        let end = if self.is_plain { end } else { Some(0) };
        Some(&self.letters[..end.unwrap_or(self.letters.len())])
    }
}

/// The name of an entry that has no longer one.
fn short_name<'a>(entry: &[u8], to: &'a mut [u8; 12]) -> &'a [u8] {
    let mut length = 0;
    let (name, ending) = (entry[..8].trim_ascii_end(), entry[8..11].trim_ascii_end());
    let dot: &[u8] = if ending.is_empty() { b"" } else { b"." };
    for part in [name, dot, ending] {
        to[length..][..part.len()].copy_from_slice(part);
        length += part.len();
    }
    &to[..length]
}

/// Fills in an entry for a directory.
fn put(entry: &mut [u8], name: &[u8; 11], cluster: u32) {
    entry[..11].copy_from_slice(name);
    entry[11] = DIRECTORY;
    // The first day that it knows.
    for at in [16, 18, 24] {
        entry[at..at + 2].copy_from_slice(&0x21u16.to_le_bytes());
    }
    point(entry, cluster);
}

fn point(entry: &mut [u8], cluster: u32) {
    entry[20..22].copy_from_slice(&((cluster >> 16) as u16).to_le_bytes());
    entry[26..28].copy_from_slice(&(cluster as u16).to_le_bytes());
}

fn place(sector: u32) -> (u32, usize) {
    const SECTORS: u32 = (BLOCK / SECTOR) as u32;
    (sector / SECTORS, (sector % SECTORS) as usize * SECTOR)
}

fn get16(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn get32(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(core::array::from_fn(|i| bytes[at + i]))
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
