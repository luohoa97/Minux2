//! Changes which versions the disk has. Only the service `updates` can do this in Minux.
//!
//! A new version goes beside the others: first its files into the store, then what the
//! bootloader needs into the first partition. Nothing leads there until one last write changes
//! the menu. If something goes wrong before that, all is as it was.
//!
//! This doesn't believe whoever sends the files. It looks at what really is on the disk, and
//! the signature has to be for that.

use crate::{
    Hex, KEPT, KEY, LIST, MENU, ORIGIN, RUNNING, SIGNATURE, TRUST, Trust, VERSIONS,
    fat::{self, Boot, Cache, Contents, MAX_CLUSTERS, Node, Used},
    menu::{self, Entry, Menu},
    protocol::Problem,
    recipe::{self, MAX_FILES, Recipe},
};
use blake2::{Blake2b512, digest::Output};
use core::{
    cell::RefCell,
    fmt::{self, Write},
};
use ext2::{BLOCK, Block, Broken, Disk, Ext2, Slot};
use sha2::{Digest, Sha256};
use signed::Statement;
use store::{File, Hash, fill, fill::Filling, list};

type Result<T> = core::result::Result<T, Problem>;

/// More than any menu needs. An entry has about 200 bytes for each file.
const MAX_MENU: usize = 64 << 10;
/// A line of the list of `/usr`.
const MAX_LINE: usize = 1024;
/// How many free blocks something small could need, such as directories.
const SPARE_BLOCKS: u64 = 64;

/// Text in a place of its own.
pub struct Text<const N: usize> {
    length: usize,
    bytes: [u8; N],
}

impl<const N: usize> Text<N> {
    pub const EMPTY: Self = Self {
        length: 0,
        bytes: [0; N],
    };

    pub fn as_str(&self) -> &str {
        str::from_utf8(&self.bytes[..self.length]).unwrap_or_default()
    }

    pub fn clear(&mut self) {
        self.length = 0;
    }
}

impl<const N: usize> Write for Text<N> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let to = self.bytes[self.length..].get_mut(..text.len());
        to.ok_or(fmt::Error)?.copy_from_slice(text.as_bytes());
        self.length += text.len();
        Ok(())
    }
}

/// Files that must stay. It only knows a part of each hash, so it can also keep others, which
/// does no harm.
struct Kept([u8; 1 << 16]);

impl Kept {
    fn place(hash: &Hash) -> (usize, u8) {
        let at = usize::from(hash[0]) << 8 | usize::from(hash[1]);
        (at, 1 << (hash[2] % 8))
    }

    fn add(&mut self, hash: &Hash) {
        let (at, bit) = Self::place(hash);
        self.0[at] |= bit;
    }

    fn has(&self, hash: &Hash) -> bool {
        let (at, bit) = Self::place(hash);
        self.0[at] & bit != 0
    }
}

/// Memory for all this, which is too much for a stack.
pub struct Memory {
    cache: Cache,
    used: Used,
    directory: Contents,
    versions: Contents,
    menu: [u8; MAX_MENU],
    new_menu: Text<MAX_MENU>,
    entry: Text<{ 24 << 10 }>,
    /// What the installed versions need, and what the new one does.
    installed: Kept,
    staged: Kept,
}

impl Memory {
    pub const EMPTY: Self = Self {
        cache: Cache::EMPTY,
        used: [0; MAX_CLUSTERS / 8],
        directory: Contents::EMPTY,
        versions: Contents::EMPTY,
        menu: [0; MAX_MENU],
        new_menu: Text::EMPTY,
        entry: Text::EMPTY,
        installed: Kept([0; 1 << 16]),
        staged: Kept([0; 1 << 16]),
    };
}

/// A partition of a disk.
struct Part<'a, D> {
    disk: &'a RefCell<D>,
    start: u32,
    count: u32,
}

impl<D> Clone for Part<'_, D> {
    fn clone(&self) -> Self {
        Self { ..*self }
    }
}

impl<D> Part<'_, D> {
    fn place(&self, block: u32) -> core::result::Result<u32, Broken> {
        match block < self.count {
            true => Ok(self.start + block),
            false => Err(Broken),
        }
    }
}

impl<D: Disk> Disk for Part<'_, D> {
    fn read(&mut self, block: u32, data: &mut Block) -> core::result::Result<(), Broken> {
        self.disk.borrow_mut().read(self.place(block)?, data)
    }

    fn write(&mut self, block: u32, data: &Block) -> core::result::Result<(), Broken> {
        self.disk.borrow_mut().write(self.place(block)?, data)
    }

    fn flush(&mut self) -> core::result::Result<(), Broken> {
        self.disk.borrow_mut().flush()
    }
}

/// Whether a disk is the one with the versions.
pub fn is_system(disk: &mut impl Disk) -> bool {
    let mut first = [0; BLOCK];
    disk.read(0, &mut first).is_ok()
        && store::find_partition(&first).is_some()
        && store::find_boot_partition(&first).is_some()
}

pub struct Machine<'a, D> {
    boot: Part<'a, D>,
    store: Ext2<'a, Part<'a, D>>,
    memory: &'a mut Memory,
    /// The file that comes in right now.
    filling: &'a mut Option<Filling>,
    /// The ID of the version that runs.
    running: &'a str,
}

impl<'a, D: Disk> Machine<'a, D> {
    /// The slots must be new.
    pub fn open(
        disk: &'a RefCell<D>,
        slots: &'a mut [Slot],
        memory: &'a mut Memory,
        filling: &'a mut Option<Filling>,
        running: &'a str,
    ) -> Result<Self> {
        let mut first = [0; BLOCK];
        disk.borrow_mut().read(0, &mut first)?;
        let part = |place: Option<(u32, u32)>| {
            let (start, count) = place.ok_or(Problem::NoDisk)?;
            Ok::<_, Problem>(Part { disk, start, count })
        };
        let boot = part(store::find_boot_partition(&first))?;
        let store = part(store::find_partition(&first))?;
        let count = store.count;
        let mut store = Ext2::open(store, count, slots)?;
        // Without one, a crash could harm the versions that are there.
        if !store.has_journal() {
            store.add_journal()?;
        }
        Ok(Self {
            boot,
            store,
            memory,
            filling,
            running,
        })
    }

    /// Writes what is installed, with a line for each thing:
    ///
    /// ```text
    /// running 0123456789abcdef
    /// trusts KEY
    /// version 0123456789abcdef
    /// title Example Distro 1 from 2026-12-29 18:00:00
    /// image ghcr.io/someone/example:latest
    /// digest sha256:9f86…
    /// ```
    ///
    /// The versions are in the order of the menu, and what comes after each is about that one.
    /// If it didn't come from inside, it has no digest, and maybe no image.
    pub fn status(&mut self, to: &mut impl Write) -> Result<()> {
        let too_long = |_| Problem::Damaged;
        let mut boot = Boot::open(self.boot.clone(), &mut self.memory.cache)?;
        writeln!(to, "running {}", self.running).map_err(too_long)?;
        if let Some(Trust { key, .. }) = read_trust(&mut boot)? {
            writeln!(to, "trusts {}", Hex(&key)).map_err(too_long)?;
        }
        let (menu, versions) = read_menu(&mut boot, &mut self.memory.menu)?;
        for entry in menu.entries() {
            let (id, title) = (entry.id(), entry.title());
            writeln!(to, "version {id}\ntitle {title}").map_err(too_long)?;
            let Some(directory) = boot.find(versions, id)? else {
                continue;
            };
            let mut text = [0; 512];
            if let Some(origin) = boot.find(directory, ORIGIN)? {
                let text = boot.read_text(origin, &mut text)?;
                if let Some((image, digest)) = recipe::parse_origin(text) {
                    writeln!(to, "image {image}\ndigest {digest}").map_err(too_long)?;
                }
            } else if let Some(image) = boot.find(directory, crate::IMAGE)? {
                let image = boot.read_text(image, &mut text)?.trim();
                if recipe::is_image(image) {
                    writeln!(to, "image {image}").map_err(too_long)?;
                }
            }
        }
        Ok(())
    }

    /// Starts a new version. What came for another one that never got complete is still there,
    /// so it doesn't have to come again.
    pub fn begin(&mut self) {
        self.memory.staged.0.fill(0);
        *self.filling = None;
    }

    /// Whether the store has a file. Then it keeps that for the new version.
    pub fn has(&mut self, hash: &Hash) -> Result<bool> {
        let found = fill::find(&mut self.store, hash)?.is_some();
        if found {
            self.memory.staged.add(hash);
        }
        Ok(found)
    }

    /// Starts to add a file of this size.
    pub fn add(&mut self, size: u64) -> Result<()> {
        *self.filling = None;
        if size > ext2::MAX_SIZE {
            return Err(Problem::Nonsense);
        }
        // Its contents, their hashes, and what the file system needs to find them.
        let blocks = size.div_ceil(BLOCK as u64);
        let needed = blocks + blocks / 32 + SPARE_BLOCKS;
        let mut tries = 0;
        while u64::from(self.store.free_blocks()?) < needed {
            // The first time, only what no version needs has to go.
            if !self.make_room(tries > 0)? {
                return Err(Problem::Full);
            }
            tries += 1;
        }
        *self.filling = Some(Filling::new(&mut self.store, size)?);
        Ok(())
    }

    /// Adds the next part of the file. See [`Filling::write`].
    pub fn part(&mut self, part: &[u8]) -> Result<()> {
        let filling = self.filling.as_mut().ok_or(Problem::Nonsense)?;
        let result = filling.write(&mut self.store, part);
        if result.is_err() {
            *self.filling = None;
        }
        Ok(result?)
    }

    /// The file is complete. Returns under which hash the store has it.
    pub fn end(&mut self) -> Result<File> {
        let filling = self.filling.take().ok_or(Problem::Nonsense)?;
        let file = filling.finish(&mut self.store)?;
        self.memory.staged.add(&file.hash);
        Ok(file)
    }

    /// Makes the new version the next one to start.
    pub fn commit(&mut self, recipe: &str) -> Result<()> {
        self.check_running()?;
        let recipe = Recipe::parse(recipe).ok_or(Problem::Nonsense)?;
        check_names(&recipe)?;
        let mut boot = Boot::open(self.boot.clone(), &mut self.memory.cache)?;
        let trust = match (read_trust(&mut boot)?, recipe.trust) {
            (Some(trust), _) => trust,
            // From now on, this disk only takes what this key signed.
            (None, Some(key)) => Trust { key, newest: 0 },
            (None, None) => return Err(Problem::NoKey),
        };
        // Without a good signature, nobody has to wait for the rest.
        Statement::signed_by(&trust.key, signed::About::Version, recipe.signature)?;

        let mut hashes = [Output::<Blake2b512>::default(); MAX_FILES];
        let (hash, key) = self.check_files(&recipe, &mut hashes)?;
        let title = Statement::read(recipe.signature).map_or("", |statement| statement.title);
        let Trust { key: old, newest } = trust;
        let statement = Statement::check(recipe.signature, &old, newest, title, &hash)?;
        if !menu::is_title(title) {
            return Err(Problem::BadSignature);
        }
        let trust = Trust {
            // The old key vouches for the next one.
            key: key.unwrap_or(old),
            newest: statement.number,
        };
        let mut id = Text::<16>::EMPTY;
        write!(id, "{}", Hex(&hash[..8])).map_err(|_| Problem::Nonsense)?;
        let id = id.as_str();

        let known = Blake2b512::digest(id);
        let files = recipe.files().zip(&hashes);
        let files = files.map(|((name, _), hash)| (name, Some(&hash[..])));
        let files = files.filter(|(name, _)| crate::is_module(name));
        let files = files.chain([(RUNNING, Some(&known[..]))]);
        let directory = format_args!("{VERSIONS}/{id}");
        let entry = &mut self.memory.entry;
        entry.clear();
        menu::write_entry(entry, title, directory, recipe.options, files)
            .map_err(|_| Problem::Nonsense)?;

        // Everything has to stay before something leads there.
        self.store.settle(0)?;
        loop {
            match self.add_version(&recipe, id, trust) {
                Err(Problem::Full) if self.make_room(true)? => {}
                result => break result?,
            }
        }
        // The new one works in any case.
        self.begin();
        let _ = self.make_room(false);
        Ok(())
    }

    /// Reads the files of a new version from the store, and checks that those of its `/usr` are
    /// there. Returns the hash of all that, and the key that it brings.
    fn check_files(
        &mut self,
        recipe: &Recipe,
        hashes: &mut [Output<Blake2b512>],
    ) -> Result<(Hash, Option<signed::Key>)> {
        let mut all = Sha256::new().chain_update(recipe.options);
        let mut key = None;
        for ((name, file), hash) in recipe.files().zip(hashes) {
            let mut start = Text::<128>::EMPTY;
            write!(start, "\n{name} {}\n", file.size).map_err(|_| Problem::Nonsense)?;
            all.update(start.as_str());
            let inode = self.find(&file)?;
            let mut own = Blake2b512::new();
            let mut lines = Lines::NEW;
            let mut block = [0; BLOCK];
            for at in (0..file.size).step_by(BLOCK) {
                let copy = |at: usize, part: &[u8]| block[at..][..part.len()].copy_from_slice(part);
                let count = self.store.read(inode, at, BLOCK, copy)?;
                let part = &block[..count];
                all.update(part);
                own.update(part);
                if name == LIST {
                    lines.add(part, |file| {
                        fill::find(&mut self.store, &file.hash)?
                            .map(drop)
                            .ok_or(Problem::Missing)
                    })?;
                }
                if name == KEY {
                    key = Some(part.try_into().map_err(|_| Problem::Nonsense)?);
                }
            }
            if name == LIST {
                lines.finish()?;
            }
            *hash = own.finalize();
        }
        Ok((all.finalize().into(), key))
    }

    /// Where the contents of a file are in the store.
    fn find(&mut self, file: &File) -> Result<u32> {
        let found = fill::find(&mut self.store, &file.hash)?.ok_or(Problem::Missing)?;
        match self.store.inode(found)?.size() == file.size {
            true => Ok(found),
            false => Err(Problem::Nonsense),
        }
    }

    /// Copies what the bootloader needs to the first partition, and changes the menu.
    fn add_version(&mut self, recipe: &Recipe, id: &str, trust: Trust) -> Result<()> {
        let mut origin = Text::<512>::EMPTY;
        let (image, digest) = (recipe.image, recipe.digest);
        writeln!(origin, "image {image}\ndigest {digest}").map_err(|_| Problem::Nonsense)?;

        let memory = &mut *self.memory;
        let used = &mut memory.used;
        let mut boot = Boot::open(self.boot.clone(), &mut memory.cache)?;
        let (menu, versions) = read_menu(&mut boot, &mut memory.menu)?;
        let entry = Menu::entry(memory.entry.as_str());
        boot.note_used(used)?;
        memory.directory.clear();
        match menu.find(id) {
            // It's there already, for example from outside. Then only where it came from can be
            // different.
            Some(_) => {
                let old = boot.find(versions, id)?.ok_or(Problem::Damaged)?;
                let mut result = Ok(());
                boot.list(old, |name, node| {
                    if name != ORIGIN && result.is_ok() {
                        result = memory.directory.add(name, node);
                    }
                })?;
                result?;
            }
            None => {
                for (name, file) in recipe.files() {
                    let inode = fill::find(&mut self.store, &file.hash)?;
                    let inode = inode.ok_or(Problem::Missing)?;
                    let mut block = [0; BLOCK];
                    let size = u32::try_from(file.size).map_err(|_| Problem::Nonsense)?;
                    let node = boot.write(used, size, false, |at, to| {
                        if at % BLOCK == 0 {
                            let copy = |at: usize, part: &[u8]| {
                                block[at..][..part.len()].copy_from_slice(part);
                            };
                            self.store.read(inode, at as u64, BLOCK, copy)?;
                        }
                        to.copy_from_slice(&block[at % BLOCK..][..to.len()]);
                        Ok::<_, Problem>(())
                    })?;
                    memory.directory.add(name, node)?;
                }
                for (name, text) in [(SIGNATURE, recipe.signature), (RUNNING, id)] {
                    let node = write_text(&mut boot, used, text)?;
                    memory.directory.add(name, node)?;
                }
            }
        }
        let origin = write_text(&mut boot, used, origin.as_str())?;
        memory.directory.add(ORIGIN, origin)?;
        let directory = boot.write_directory(used, &mut memory.directory, versions)?;
        let entry = menu.find(id).unwrap_or(entry);
        let mut menu = menu;
        menu.put_first(entry, self.running);
        let new = Change {
            menu,
            directory: Some((id, directory)),
            trust: Some(trust),
        };
        new.write(&mut boot, used, &mut memory.versions, &mut memory.new_menu)
    }

    /// Makes an installed version the next one, or the one from before. Returns its ID.
    pub fn choose(&mut self, wanted: Option<&str>) -> Result<[u8; 16]> {
        self.check_running()?;
        let memory = &mut *self.memory;
        let mut boot = Boot::open(self.boot.clone(), &mut memory.cache)?;
        let (mut menu, _) = read_menu(&mut boot, &mut memory.menu)?;
        let found = match wanted {
            Some(id) => menu.find(id),
            None => menu.previous(self.running),
        };
        let found = found.ok_or(Problem::NoVersion)?;
        let id = found.id().as_bytes();
        let id = id.try_into().map_err(|_| Problem::Damaged)?;
        if menu.entries().next() != Some(found) {
            menu.put_first(found, self.running);
            boot.note_used(&mut memory.used)?;
            let new = Change {
                menu,
                directory: None,
                trust: None,
            };
            new.write(
                &mut boot,
                &mut memory.used,
                &mut memory.versions,
                &mut memory.new_menu,
            )?;
        }
        Ok(id)
    }

    /// Without knowing which version runs, this could remove that one.
    fn check_running(&mut self) -> Result<()> {
        let mut boot = Boot::open(self.boot.clone(), &mut self.memory.cache)?;
        let (menu, _) = read_menu(&mut boot, &mut self.memory.menu)?;
        match menu.find(self.running) {
            Some(_) => Ok(()),
            None => Err(Problem::TooOld),
        }
    }

    /// Removes files that no version needs. Before that, it can also remove the oldest version.
    /// Returns false if there is none that may go.
    fn make_room(&mut self, remove_version: bool) -> Result<bool> {
        self.check_running()?;
        let memory = &mut *self.memory;
        let mut boot = Boot::open(self.boot.clone(), &mut memory.cache)?;
        let (mut menu, _) = read_menu(&mut boot, &mut memory.menu)?;
        if remove_version {
            if !menu.drop_oldest(self.running) {
                return Ok(false);
            }
            boot.note_used(&mut memory.used)?;
            let new = Change {
                menu,
                directory: None,
                trust: None,
            };
            new.write(
                &mut boot,
                &mut memory.used,
                &mut memory.versions,
                &mut memory.new_menu,
            )?;
        }
        // If one of the lists can't be read, nothing gets removed.
        let installed = &mut memory.installed;
        installed.0.fill(0);
        let (menu, versions) = read_menu(&mut boot, &mut memory.menu)?;
        for entry in menu.entries() {
            let directory = boot.find(versions, entry.id())?.ok_or(Problem::Damaged)?;
            let list = boot.find(directory, LIST)?.ok_or(Problem::Damaged)?;
            let mut lines = Lines::NEW;
            let mut result = Ok(());
            boot.read(list, |part| {
                if result.is_ok() {
                    result = lines.add(part, |file| {
                        installed.add(&file.hash);
                        Ok(())
                    });
                }
            })?;
            result?;
            lines.finish()?;
        }
        let staged = &memory.staged;
        let keeps = |hash: &Hash| installed.has(hash) || staged.has(hash);
        fill::sweep(&mut self.store, keeps)?;
        self.store.settle(0)?;
        Ok(true)
    }
}

/// What is new on the first partition.
struct Change<'a> {
    menu: Menu<'a>,
    /// A version that has its files there now, but isn't in the directory of all versions.
    directory: Option<(&'a str, Node)>,
    trust: Option<Trust>,
}

impl Change<'_> {
    fn write<D: Disk>(
        self,
        boot: &mut Boot<D>,
        used: &mut Used,
        all: &mut Contents,
        text: &mut Text<MAX_MENU>,
    ) -> Result<()> {
        let root = boot.root();
        let old = boot.find(root, VERSIONS)?.ok_or(Problem::Damaged)?;
        all.clear();
        for entry in self.menu.entries() {
            let id = entry.id();
            let node = match self.directory {
                Some((new, node)) if new == id => node,
                _ => boot.find(old, id)?.ok_or(Problem::Damaged)?,
            };
            all.add(id, node)?;
        }
        text.clear();
        write!(text, "{}", self.menu).map_err(|_| Problem::Damaged)?;
        let menu = write_text(boot, used, text.as_str())?;
        let versions = boot.write_directory(used, all, root)?;
        let mut new = [(MENU, menu), (VERSIONS, versions), ("", menu)];
        let mut count = 2;
        if let Some(trust) = self.trust {
            let mut text = Text::<256>::EMPTY;
            write!(text, "{trust}").map_err(|_| Problem::Nonsense)?;
            new[2] = (TRUST, write_text(boot, used, text.as_str())?);
            count = 3;
        }
        boot.switch(&new[..count])?;
        // Even if this fails, the disk is in order. It only has less room.
        let _ = boot.tidy(used, versions);
        Ok(())
    }
}

fn write_text<D: Disk>(boot: &mut Boot<D>, used: &mut Used, text: &str) -> Result<Node> {
    boot.write(used, text.len() as u32, false, |at, to| {
        to.copy_from_slice(&text.as_bytes()[at..][..to.len()]);
        Ok(())
    })
}

/// The menu, and the directory with the versions.
fn read_menu<'t, D: Disk>(boot: &mut Boot<D>, to: &'t mut [u8]) -> Result<(Menu<'t>, Node)> {
    let root = boot.root();
    let menu = boot.find(root, MENU)?.ok_or(Problem::Damaged)?;
    let versions = boot.find(root, VERSIONS)?.ok_or(Problem::Damaged)?;
    let menu = Menu::parse(boot.read_text(menu, to)?);
    const { assert!(KEPT < menu::MAX) };
    match menu.entries().all(|entry: Entry| fat::is_name(entry.id())) {
        true => Ok((menu, versions)),
        false => Err(Problem::Damaged),
    }
}

/// Nothing if the disk takes everything that `cargo xtask` gives it.
fn read_trust<D: Disk>(boot: &mut Boot<D>) -> Result<Option<Trust>> {
    let root = boot.root();
    // Those from before there were updates don't always have the file.
    let file = boot.find(root, TRUST)?.ok_or(Problem::TooOld)?;
    let mut text = [0; 256];
    match boot.read_text(file, &mut text)? {
        "" => Ok(None),
        text => Trust::parse(text).ok_or(Problem::Damaged).map(Some),
    }
}

/// The names end up in the menu, and the bootloader gives Minux files by them.
fn check_names(recipe: &Recipe) -> Result<()> {
    let names = || recipe.files().map(|(name, _)| name);
    let is_right = |(i, name): (usize, &str)| {
        fat::is_name(name)
            && ![SIGNATURE, ORIGIN, RUNNING].contains(&name)
            && !names()
                .take(i)
                .any(|other| other.eq_ignore_ascii_case(name))
    };
    let fits = names().next() == Some("kernel")
        && names().any(|name| name == LIST)
        && names().enumerate().all(is_right);
    fits.then_some(()).ok_or(Problem::Nonsense)
}

/// Reads a list of `/usr` that comes in parts.
struct Lines {
    line: [u8; MAX_LINE],
    length: usize,
    is_first: bool,
}

impl Lines {
    const NEW: Self = Self {
        line: [0; MAX_LINE],
        length: 0,
        is_first: true,
    };

    /// Calls `f` with the files in all lines that are complete now.
    fn add(&mut self, part: &[u8], mut f: impl FnMut(File) -> Result<()>) -> Result<()> {
        for piece in part.split_inclusive(|c| *c == b'\n') {
            let to = self.line[self.length..].get_mut(..piece.len());
            to.ok_or(Problem::Nonsense)?.copy_from_slice(piece);
            self.length += piece.len();
            let line = &self.line[..self.length];
            if line.last() != Some(&b'\n') {
                continue;
            }
            self.length = 0;
            if core::mem::take(&mut self.is_first) {
                if line != list::START.as_bytes() {
                    return Err(Problem::Nonsense);
                }
                continue;
            }
            let line = &line[..line.len() - 1];
            if let Some(file) = list::file_in(line).map_err(|_| Problem::Nonsense)? {
                f(file)?;
            }
        }
        Ok(())
    }

    fn finish(self) -> Result<()> {
        match self.length == 0 && !self.is_first {
            true => Ok(()),
            false => Err(Problem::Nonsense),
        }
    }
}
