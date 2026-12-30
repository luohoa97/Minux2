//! Disks for the virtual machine.

use crate::Result;
use ext2::{BLOCK, Block, Broken, Disk, Ext2, Label, ROOT, Slot};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::FileExt,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

/// 256 MB. It only takes up what Minux writes.
const BLOCKS: u32 = 65536;

/// 1 GB for `/usr`, where several versions of a desktop have to fit. Older ones had 256 MB.
pub const STORE_BLOCKS: u32 = 262_144;

/// A file system in a file.
pub struct Image {
    file: File,
    start: u64,
}

impl Image {
    /// `start` says where it is, in bytes.
    pub fn new(file: File, start: u64) -> Self {
        Self { file, start }
    }

    fn place(&self, block: u32) -> u64 {
        self.start + u64::from(block) * BLOCK as u64
    }
}

impl Disk for Image {
    fn read(&mut self, block: u32, data: &mut Block) -> std::result::Result<(), Broken> {
        let place = self.place(block);
        self.file.read_exact_at(data, place).map_err(|_| Broken)
    }

    fn write(&mut self, block: u32, data: &Block) -> std::result::Result<(), Broken> {
        let place = self.place(block);
        self.file.write_all_at(data, place).map_err(|_| Broken)
    }

    fn flush(&mut self) -> std::result::Result<(), Broken> {
        self.file.flush().map_err(|_| Broken)
    }
}

/// Makes a disk with an empty ext2 file system. There must be none yet.
pub fn create(path: &Path) -> Result<()> {
    // Only a finished one gets the name.
    let new = path.with_extension("img.new");
    format(&mut make_file(&new, BLOCKS)?, BLOCKS, "minux")?;
    fs::rename(new, path)?;
    Ok(())
}

/// A file for `/usr`, or a directory if it has no contents.
#[derive(Clone)]
pub struct Entry {
    pub path: String,
    pub contents: Option<Vec<u8>>,
}

/// Makes a disk with only the store, in place of an older one. Returns the list for the
/// file service. Directories must come before what is in them.
pub fn create_system(path: &Path, entries: &[Entry]) -> Result<String> {
    let new = path.with_extension("img.new");
    fill_store(make_file(&new, STORE_BLOCKS)?, [entries])?;
    fs::rename(&new, path)?;
    list(entries)
}

/// The list of these files, with their hashes.
pub fn list(entries: &[Entry]) -> Result<String> {
    let mut list = store::list::START.to_owned();
    // Many commands are the same program.
    let mut known = HashMap::new();
    for Entry { path, contents } in entries {
        if path.contains('\n') {
            return Err(format!("the list can't have a file called {path:?}").into());
        }
        list += &match contents {
            None => format!("directory {path}\n"),
            Some(contents) => {
                let file = known.entry(contents);
                let file = file.or_insert_with(|| store::make::measure(contents).0);
                let hash = store::digits(&file.hash);
                format!("file {} {} {path}\n", str::from_utf8(&hash)?, file.size)
            }
        };
    }
    Ok(list)
}

/// Has a file in the user's home on a disk, where older versions of Minux had that.
pub fn add_old_home(path: &Path) -> Result<()> {
    add_file(path, &["users", "me"], "note", b"from before\n")
}

/// Has the icon on a disk that LXQt's desktop made for the home in older versions of Minux.
pub fn add_old_icon(path: &Path) -> Result<()> {
    let icon = b"[Desktop Entry]\nType=Application\nExec=pcmanfm-qt /var/home/me\n\
        Icon=user-home\nName=me\n";
    let directories = ["home", "me", "Desktop"];
    add_file(path, &directories, "user-home.desktop", icon)
}

/// Adds a file in new directories.
fn add_file(path: &Path, directories: &[&str], name: &str, text: &[u8]) -> Result<()> {
    let failed = |problem| format!("can't add {name}: {problem:?}");
    let mut slots = vec![Slot::EMPTY; 256];
    let file = File::options().read(true).write(true).open(path)?;
    let mut disk = Ext2::open(Image::new(file, 0), BLOCKS, &mut slots).map_err(failed)?;
    let mut directory = ROOT;
    for name in directories {
        let made = disk.create(directory, name.as_bytes(), true, 0);
        directory = made.map_err(failed)?;
    }
    let file = disk.create(directory, name.as_bytes(), false, 0);
    let file = file.map_err(failed)?;
    let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&text[at..][..to.len()]);
    disk.write(file, 0, text.len(), 0, copy).map_err(failed)?;
    disk.settle(0).map_err(failed)?;
    Ok(())
}

/// Makes a store with the contents of all these.
pub fn fill_store<'a>(mut image: Image, all: impl IntoIterator<Item = &'a [Entry]>) -> Result<()> {
    format(&mut image, STORE_BLOCKS, store::LABEL)?;
    let failed = |problem| format!("can't write the store: {problem:?}");
    let mut slots = vec![Slot::EMPTY; 256];
    let mut disk = Ext2::open(image, STORE_BLOCKS, &mut slots).map_err(failed)?;
    let all = all.into_iter().flatten();
    let all: HashSet<_> = all.filter_map(|entry| entry.contents.as_ref()).collect();
    for contents in all {
        store::make::add(&mut disk, contents).map_err(failed)?;
    }
    disk.settle(0).map_err(failed)?;
    Ok(())
}

pub type Store<'a> = store::Store<'a, Image>;

/// Opens a store to read from it.
pub fn with_store<T>(image: Image, run: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
    let mut slots = vec![Slot::EMPTY; 256];
    let mut checked = vec![store::Slot::EMPTY; 64];
    let disk = Ext2::open(image, STORE_BLOCKS, &mut slots)
        .map_err(|problem| format!("can't open the store: {problem:?}"))?;
    run(&mut Store::new(disk, &mut checked))
}

/// Reads a whole file, which must have the size of `contents`.
pub fn read_store(store: &mut Store, file: &store::File, contents: &mut [u8]) -> Result<()> {
    let length = contents.len();
    store
        .read(file, 0, length, |at, part| {
            contents[at..][..part.len()].copy_from_slice(part);
        })
        .map_err(|problem| format!("can't read a file from the store: {problem:?}"))?;
    Ok(())
}

/// Copies a disk, and changes one byte in a block that starts like this.
pub fn copy_with_damage(from: &Path, to: &Path, start: &[u8]) -> Result<()> {
    let mut data = fs::read(from)?;
    let mut blocks = data.chunks_mut(BLOCK);
    let block = blocks.find(|block| block.starts_with(start));
    block.ok_or("the disk doesn't have that")?[0] ^= 1;
    fs::write(to, data)?;
    Ok(())
}

fn make_file(path: &Path, blocks: u32) -> Result<Image> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    file.set_len(u64::from(blocks) * BLOCK as u64)?;
    Ok(Image::new(file, 0))
}

fn format(image: &mut Image, blocks: u32, name: &str) -> Result<()> {
    let mut id = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut id)?;
    // Marks it as a random UUID.
    id[6] = id[6] & 0x0f | 0x40;
    id[8] = id[8] & 0x3f | 0x80;
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let label = Label {
        name,
        id,
        time: u32::try_from(time)?,
    };
    ext2::format(image, blocks, &label).map_err(|Broken| "can't write to the disk".into())
}

/// Has Linux's own tool look for mistakes, if this computer has it. If the disk was in
/// use until the end, that first does what the journal says, in a copy.
pub fn check(path: &Path, was_in_use: bool) -> Result<()> {
    let copy = path.with_extension("check");
    fs::copy(path, &copy)?;
    let (options, allowed) = if was_in_use { ("-fp", 1) } else { ("-fn", 0) };
    let run = Command::new("e2fsck").arg(options).arg(&copy).output();
    fs::remove_file(copy)?;
    let Ok(run) = run else {
        return Ok(());
    };
    let text = String::from_utf8_lossy(&run.stdout);
    // It may only do what comes after any restart, and not repair anything.
    let is_normal = |line: &str| {
        let normal = ["recovering journal", " files (", "learing orphaned"];
        normal.iter().any(|part| line.contains(part)) || line.contains("FILE SYSTEM WAS MODIFIED")
    };
    match run.status.code() {
        Some(code) if code <= allowed && (!was_in_use || text.lines().all(is_normal)) => Ok(()),
        _ => Err(format!("e2fsck: {text}").into()),
    }
}

/// Makes sure that none of these texts is anywhere on a disk, not even in what is free there.
pub fn check_hidden(path: &Path, hidden: &[&str]) -> Result<()> {
    if hidden.is_empty() {
        return Ok(());
    }
    let disk = fs::read(path)?;
    for text in hidden {
        if memchr::memmem::find(&disk, text.as_bytes()).is_some() {
            return Err(format!("{text:?} is on the disk for everyone to read").into());
        }
    }
    Ok(())
}

/// Reads the container of someone's encrypted home.
struct Home<'a> {
    disk: Ext2<'a, Image>,
    file: u32,
}

impl homes::Storage for Home<'_> {
    fn read(&mut self, at: u64, to: &mut [u8]) -> std::result::Result<(), homes::Failure> {
        let length = to.len();
        let copy = |at: usize, part: &[u8]| to[at..][..part.len()].copy_from_slice(part);
        match self.disk.read(self.file, at, length, copy) {
            Ok(count) if count == length => Ok(()),
            _ => Err(homes::Failure::Broken),
        }
    }

    fn write(&mut self, _: u64, _: &[u8]) -> std::result::Result<(), homes::Failure> {
        Err(homes::Failure::Broken)
    }

    fn flush(&mut self) -> std::result::Result<(), homes::Failure> {
        Err(homes::Failure::Broken)
    }
}

/// The key for a home on a disk that may be in use.
pub fn home_key(path: &Path, user: &str, password: &str) -> Result<homes::Key> {
    let failed = |problem| format!("can't find the home of {user}: {problem:?}");
    let copy = path.with_extension("key");
    fs::copy(path, &copy)?;
    let file = File::options().read(true).write(true).open(&copy)?;
    fs::remove_file(copy)?;
    let mut slots = vec![Slot::EMPTY; 256];
    let mut disk = Ext2::open(Image::new(file, 0), BLOCKS, &mut slots).map_err(failed)?;
    let mut place = ROOT;
    for name in ["lib", "homes", &format!("{user}{}", homes::ENDING)] {
        let found = disk.find(place, name.as_bytes()).map_err(failed)?;
        place = found.ok_or_else(|| format!("there is no {name}"))?;
    }
    let mut home = Home { disk, file: place };
    let key = homes::unlock(&mut home, password.as_bytes());
    Ok(key.map_err(|problem| format!("can't unlock the home of {user}: {problem:?}"))?)
}

/// Where a part of a secret is in a copy of the computer's memory. A quarter of a key would
/// already help someone.
pub fn find_parts(memory: &[u8], secret: &[u8]) -> Vec<usize> {
    let parts = secret.chunks_exact(16);
    parts
        .flat_map(|part| memchr::memmem::find_iter(memory, part).collect::<Vec<_>>())
        .collect()
}
