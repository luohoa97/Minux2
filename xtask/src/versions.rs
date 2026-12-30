//! The disk that Minux starts from, with a few versions of the system.
//!
//! It has two partitions. The bootloader reads the first, a FAT file system with the boot
//! menu and, for each version, a directory with the kernel, the first programs, and the
//! list of what is in `/usr`. The second is the store, which has the contents of `/usr`
//! for all of them. A file that several versions have is there only once.

use crate::{
    Result,
    disk::{self, Entry, Image},
};
use blake2::{Blake2b512, digest::Output};
use sha2::{Digest, Sha256};
use signed::{Refusal, Statement};
use std::{
    collections::HashSet,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    process::Command,
    sync::Mutex,
};
use store::list;
use system_core::{KEPT, KEY, LIST, MENU, RUNNING, SIGNATURE, TRUST, Trust, menu, menu::Menu};

const SECTOR: u64 = 512;
/// The bootloader has its own code before this.
const BOOT_START: u64 = 2048;
/// 1 GB. The disk only takes up what is in use.
const BOOT_SECTORS: u64 = 1 << 21;
/// The file system there gives files room in steps of so many bytes, or fewer.
const BOOT_CLUSTER: usize = 1 << 15;
const STORE_START: u64 = BOOT_START + BOOT_SECTORS;
const STORE_SECTORS: u64 = disk::STORE_BLOCKS as u64 * ext2::BLOCK as u64 / SECTOR;

pub struct Version {
    /// Names its directory. It's a hash of everything else but the title.
    id: String,
    /// What the boot menu needs to start it.
    entry: String,
    /// What goes in its directory.
    files: Vec<(String, Vec<u8>)>,
    usr: Vec<Entry>,
}

/// A version that isn't on a disk yet.
pub struct Offer {
    title: String,
    /// The whole hash that its name is the start of. A signature is for this.
    pub hash: [u8; 32],
    key: Option<signed::Key>,
    signature: Option<String>,
    is_from_here: bool,
    version: Version,
}

impl Offer {
    pub fn with_signature(mut self, signature: String) -> Self {
        self.signature = Some(signature);
        self
    }

    /// `cargo xtask` just built this from the sources here. Whoever does that also has the disk
    /// as a file, and could change anything on it. So it needs no signature, and what the disk
    /// trusts stays the same. Images that come from somewhere else still need one.
    pub fn from_here(mut self) -> Self {
        self.is_from_here = true;
        self
    }

    /// Whether a disk takes this as its newest version, and what it trusts after that.
    fn check(&self, trust: Option<Trust>) -> std::result::Result<Option<Trust>, Refused> {
        if self.is_from_here {
            return Ok(trust);
        }
        let trust = match (trust, self.key) {
            (Some(trust), _) => trust,
            // Whoever starts with a distro has to trust it once.
            (None, Some(key)) => Trust { key, newest: 0 },
            (None, None) if self.signature.is_some() => {
                return Err(Refused {
                    is_older: false,
                    why: "the image is signed, but has no public key".into(),
                });
            }
            (None, None) => return Ok(None),
        };
        let key = signed::to_hex(&trust.key);
        let refuse = |why: &dyn std::fmt::Display, is_older| Refused {
            is_older,
            why: format!("didn't take {:?}: {why}. The key is {key}", self.title),
        };
        let signature = self.signature.as_deref();
        let signature = signature.ok_or_else(|| refuse(&"it isn't signed", false))?;
        let (newest, title) = (trust.newest, &self.title);
        let statement = Statement::check(signature, &trust.key, newest, title, &self.hash);
        let statement = statement.map_err(|why| refuse(&why, why == Refusal::Older))?;
        Ok(Some(Trust {
            // The old key vouches for the next one.
            key: self.key.unwrap_or(trust.key),
            newest: statement.number,
        }))
    }
}

/// Why a disk doesn't take a version.
struct Refused {
    is_older: bool,
    why: String,
}

impl Offer {
    /// The kernel must be the first file. The list gets its contents from `usr`.
    pub fn new(
        title: &str,
        options: &str,
        mut files: Vec<(String, Vec<u8>)>,
        usr: Vec<Entry>,
    ) -> Result<Self> {
        let list = files.iter_mut().find(|(name, _)| name == LIST);
        list.ok_or("a version needs a list")?.1 = disk::list(&usr)?.into();
        let key = files.iter().find(|(name, _)| name == KEY);
        let key = key.map(|(_, key)| key[..].try_into()).transpose()?;
        let mut id = Sha256::new().chain_update(options);
        for (name, contents) in &files {
            id.update(format!("\n{name} {}\n", contents.len()));
            id.update(contents);
        }
        let hash: [u8; 32] = id.finalize().into();
        let id = system_core::Hex(&hash[..8]).to_string();
        files.push((RUNNING.to_owned(), id.clone().into()));
        let modules = files
            .iter()
            .filter(|(name, _)| system_core::is_module(name));
        let named: Vec<_> = modules
            .map(|(name, contents)| (name.as_str(), Some(Blake2b512::digest(contents))))
            .collect();
        Ok(Self {
            title: title.to_owned(),
            hash,
            key,
            signature: None,
            is_from_here: false,
            version: Version {
                entry: entry(title, &format!("versions/{id}"), options, &named),
                id,
                files,
                usr,
            },
        })
    }
}

/// The part of the bootloader's settings that starts Minux. The first file is the kernel.
/// If they come with hashes, the bootloader checks them.
pub fn entry(
    title: &str,
    directory: &str,
    options: &str,
    files: &[(&str, Option<Output<Blake2b512>>)],
) -> String {
    let files = files.iter().map(|(name, hash)| (*name, hash.as_deref()));
    let mut text = String::new();
    let written = menu::write_entry(&mut text, title, directory, options, files);
    written.expect("there's room in a string");
    text
}

/// Puts a version first in the boot menu. If it's there already, nothing changes. The
/// menu also has `settings`. Returns how many versions there are.
///
/// It writes a whole new disk, which replaces the old one at the very end. So stopping it
/// halfway does no harm. A disk that trusts a key only takes what [`Offer::check`] allows.
pub fn install(path: &Path, new: Offer, limine: &Path, settings: &str) -> Result<usize> {
    // Most of the time nothing changed. The rest takes a lot longer than this.
    if let Ok((menu, count)) = read_menu(path)
        && menu.starts_with(&start_of_menu(count, settings))
        && let Some(first) = Menu::parse(&menu).entries().next()
        && first.id() == new.version.id
        // Disks from before `system update` don't have what that needs.
        && first.is_known()
    {
        return Ok(count);
    }
    let trust = match path.exists() {
        true => read_trust(path)?,
        false => None,
    };
    let trust = match new.check(trust) {
        // The system on it got a newer version by itself, so people want that one.
        Err(Refused {
            is_older: true,
            why,
        }) => {
            println!("{why}");
            println!("The disk starts what it has: {}", path.display());
            return Ok(read_menu(path)?.1);
        }
        Err(Refused { why, .. }) => {
            return Err(format!(
                "{why}\nTo start over without the versions on this disk, delete {}. \
                 Your own files aren't on that one",
                path.display()
            )
            .into());
        }
        Ok(trust) => trust,
    };
    let mut version = new.version;
    if let Some(signature) = new.signature {
        version.files.push((SIGNATURE.to_owned(), signature.into()));
    }
    let mut versions = match path.exists() {
        true => read(path).unwrap_or_else(|error| {
            println!("Can't read the older versions, so they're gone: {error}");
            Vec::new()
        }),
        false => Vec::new(),
    };
    versions.retain(|old| old.id != version.id);
    versions.insert(0, version);
    versions.truncate(KEPT);
    let kept = fitting(&versions, disk::STORE_BLOCKS, BOOT_SECTORS * SECTOR);
    if kept < versions.len() {
        println!("The disk has no room for all older versions, so the oldest are gone");
        versions.truncate(kept);
    }

    let unfinished = path.with_extension("img.new");
    write(
        &unfinished,
        &versions,
        &start_of_menu(versions.len(), settings),
        limine,
        trust,
    )?;
    fs::rename(&unfinished, path)?;
    Ok(versions.len())
}

/// How many of these fit in a store with so many blocks, and in a boot partition with so many bytes, from the newest. The first one always counts, so that
/// its error says what is wrong.
fn fitting(versions: &[Version], room: u32, boot_room: u64) -> usize {
    /// What the store has beside the files: its tables and directories.
    const OTHERS: usize = 8192;
    let mut known = HashSet::new();
    let mut blocks = OTHERS;
    // Every version has its own files there, also if they are the same. The rest is for tables,
    // directories, the bootloader and its menu.
    let boot_room = boot_room - boot_room / 64;
    let mut boot = 0;
    for (count, version) in versions.iter().enumerate() {
        for contents in version
            .usr
            .iter()
            .filter_map(|entry| entry.contents.as_ref())
        {
            if known.insert(contents) {
                let own = contents.len().div_ceil(ext2::BLOCK);
                // And the hashes of these blocks, and where they are.
                blocks += own + own / 100 + 2;
            }
        }
        let files = version.files.iter();
        boot += files
            .map(|(_, contents)| contents.len().next_multiple_of(BOOT_CLUSTER) as u64)
            .sum::<u64>();
        if blocks > room as usize || boot > boot_room {
            return count.max(1);
        }
    }
    versions.len()
}

fn start_of_menu(count: usize, settings: &str) -> String {
    let mut text = String::new();
    menu::write_settings(&mut text, count, settings).expect("there's room in a string");
    text
}

fn write(
    path: &Path,
    versions: &[Version],
    settings: &str,
    limine: &Path,
    trust: Option<Trust>,
) -> Result<()> {
    let mut file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    file.set_len((STORE_START + STORE_SECTORS) * SECTOR)?;
    file.write_all(&partitions())?;

    let mut boot = Part::new(file.try_clone()?);
    let options = fatfs::FormatVolumeOptions::new()
        .volume_label(*b"MINUX BOOT ")
        .fat_type(fatfs::FatType::Fat32);
    fatfs::format_volume(&mut boot, options)?;
    let boot = fatfs::FileSystem::new(boot, fatfs::FsOptions::new())?;
    let root = boot.root_dir();
    let put = |to: &fatfs::Dir<Part>, name: &str, contents: &[u8]| -> Result<()> {
        let mut file = to.create_file(name)?;
        file.write_all(contents)?;
        file.flush()?;
        Ok(())
    };
    let entries: Vec<_> = versions.iter().map(|v| v.entry.as_str()).collect();
    let menu = format!("{settings}\n{}", entries.join("\n"));
    put(&root, MENU, menu.as_bytes())?;
    // Empty if it takes everything. Minux itself can only change files that are there.
    let trust = trust.map(|trust| trust.to_string());
    put(&root, TRUST, trust.unwrap_or_default().as_bytes())?;
    let loader = "limine-bios.sys";
    put(&root, loader, &fs::read(limine.join(loader))?)?;
    let all = root.create_dir("versions")?;
    for version in versions {
        let directory = all.create_dir(&version.id)?;
        for (name, contents) in &version.files {
            put(&directory, name, contents)?;
        }
    }
    drop((all, root));
    boot.unmount()?;

    let store = Image::new(file.try_clone()?, STORE_START * SECTOR);
    disk::fill_store(store, versions.iter().map(|version| &version.usr[..]))?;
    // The bootloader's own tool, which adds the code that the computer starts.
    let tool = tool(limine)?;
    crate::check(
        Command::new(tool)
            .args(["bios-install", "--quiet"])
            .arg(path),
    )?;
    file.sync_all()?;
    Ok(())
}

/// The first sector, with the table of partitions.
fn partitions() -> [u8; SECTOR as usize] {
    let mut sector = [0; SECTOR as usize];
    let table = [
        (0x80, 0x0c, BOOT_START, BOOT_SECTORS),
        (0, store::PARTITION_KIND, STORE_START, STORE_SECTORS),
    ];
    for (i, (active, kind, start, count)) in table.into_iter().enumerate() {
        let entry = &mut sector[446 + 16 * i..][..16];
        // The old way to say where it is, which can't reach this far.
        entry[1..4].copy_from_slice(&[0xfe, 0xff, 0xff]);
        entry[5..8].copy_from_slice(&[0xfe, 0xff, 0xff]);
        (entry[0], entry[4]) = (active, kind);
        entry[8..12].copy_from_slice(&(start as u32).to_le_bytes());
        entry[12..].copy_from_slice(&(count as u32).to_le_bytes());
    }
    sector[510..].copy_from_slice(&[0x55, 0xaa]);
    sector
}

/// How many versions a disk has.
pub fn count(path: &Path) -> Result<usize> {
    Ok(read_menu(path)?.1)
}

/// The text of the boot menu, and how many versions it has.
fn read_menu(path: &Path) -> Result<(String, usize)> {
    let boot = fatfs::FileSystem::new(Part::new(File::open(path)?), fatfs::FsOptions::new())?;
    let mut menu = String::new();
    boot.root_dir().open_file(MENU)?.read_to_string(&mut menu)?;
    let count = Menu::parse(&menu).entries().count();
    Ok((menu, count))
}

/// Fails if it isn't clear. Then nobody can tell what the disk may take.
fn read_trust(path: &Path) -> Result<Option<Trust>> {
    let read = || -> Result<_> {
        let boot = fatfs::FileSystem::new(Part::new(File::open(path)?), fatfs::FsOptions::new())?;
        let mut text = String::new();
        match boot.root_dir().open_file(TRUST) {
            Ok(mut file) => file.read_to_string(&mut text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if text.is_empty() {
            return Ok(None);
        }
        Ok(Some(Trust::parse(&text).ok_or("it makes no sense")?))
    };
    let explain = |error| {
        format!(
            "can't read which key {} trusts: {error}. Delete it to start over",
            path.display()
        )
    };
    Ok(read().map_err(explain)?)
}

/// The versions on a disk, in the order of the menu. Leaves out those with damage.
fn read(path: &Path) -> Result<Vec<Version>> {
    let file = File::open(path)?;
    let boot = Part::new(file.try_clone()?);
    let boot = fatfs::FileSystem::new(boot, fatfs::FsOptions::new())?;
    let root = boot.root_dir();
    let mut menu = String::new();
    root.open_file(MENU)?.read_to_string(&mut menu)?;
    let store = Image::new(file, STORE_START * SECTOR);
    disk::with_store(store, |store| {
        let mut versions = Vec::new();
        for entry in menu.split("\n/").skip(1) {
            let entry = format!("/{}\n", entry.trim_end());
            let title = entry.lines().next().unwrap_or_default();
            match read_version(&root, store, &entry) {
                Ok(version) => versions.push(version),
                Err(error) => println!("Leaving out {}: {error}", &title[1..]),
            }
        }
        Ok(versions)
    })
}

fn read_version(root: &fatfs::Dir<Part>, store: &mut disk::Store, entry: &str) -> Result<Version> {
    let id = entry
        .split_once("path: boot():/versions/")
        .and_then(|(_, rest)| rest.split_once('/'))
        .ok_or("it isn't clear where it is")?
        .0;
    let mut files = Vec::new();
    for file in root.open_dir(&format!("versions/{id}"))?.iter() {
        let file = file?;
        if file.is_file() {
            let mut contents = Vec::new();
            file.to_file().read_to_end(&mut contents)?;
            files.push((file.file_name(), contents));
        }
    }
    let (_, list) = files
        .iter()
        .find(|(name, _)| name == LIST)
        .ok_or("it has no list")?;
    let mut usr = Vec::new();
    for item in list::entries(list) {
        let (path, contents) = match item.map_err(|_| "its list makes no sense")? {
            list::Entry::Directory { path } => (path, None),
            list::Entry::File {
                path,
                size,
                hash_at,
            } => {
                let file = list::read_hash(list, hash_at, size).ok_or("a hash is missing")?;
                let mut contents = vec![0; usize::try_from(size)?];
                disk::read_store(store, &file, &mut contents)?;
                (path, Some(contents))
            }
        };
        usr.push(Entry {
            path: str::from_utf8(path)?.to_owned(),
            contents,
        });
    }
    Ok(Version {
        id: id.to_owned(),
        entry: entry.to_owned(),
        files,
        usr,
    })
}

/// Builds the bootloader's tool once.
fn tool(limine: &Path) -> Result<std::path::PathBuf> {
    static BUILDING: Mutex<()> = Mutex::new(());
    let _only_one = BUILDING.lock();
    let tool = limine.with_file_name("limine-tool");
    if !tool.exists() {
        let new = limine.with_file_name(format!("limine-tool-{}", std::process::id()));
        crate::check(
            Command::new("cc")
                .args(["-O2", "-std=c99", "-D_FILE_OFFSET_BITS=64", "-o"])
                .arg(&new)
                .arg(limine.join("limine.c")),
        )?;
        fs::rename(&new, &tool)?;
    }
    Ok(tool)
}

/// The first partition, as if it was a file.
struct Part {
    file: File,
    at: u64,
}

impl Part {
    fn new(file: File) -> Self {
        Self { file, at: 0 }
    }

    /// How much of a buffer fits before the end.
    fn fits(&self, length: usize) -> usize {
        let left = BOOT_SECTORS * SECTOR - self.at;
        length.min(usize::try_from(left).unwrap_or(usize::MAX))
    }
}

impl Read for Part {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let fits = self.fits(buffer.len());
        let place = BOOT_START * SECTOR + self.at;
        let count = std::os::unix::fs::FileExt::read_at(&self.file, &mut buffer[..fits], place)?;
        self.at += count as u64;
        Ok(count)
    }
}

impl Write for Part {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let fits = self.fits(buffer.len());
        let place = BOOT_START * SECTOR + self.at;
        let count = std::os::unix::fs::FileExt::write_at(&self.file, &buffer[..fits], place)?;
        self.at += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Seek for Part {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let end = BOOT_SECTORS * SECTOR;
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
            SeekFrom::End(by) => end.checked_add_signed(by),
        };
        let at = at.filter(|at| *at <= end);
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(name: &str, key: Option<signed::Key>) -> Offer {
        let file = |name: &str, contents: &[u8]| (name.to_owned(), contents.to_owned());
        let files = vec![
            file("kernel", name.as_bytes()),
            file(LIST, b""),
            file("program", b"some program"),
        ];
        let mut files = files;
        files.extend(key.map(|key| (KEY.to_owned(), key.to_vec())));
        let entry = |path: &str, contents: Option<Vec<u8>>| Entry {
            path: path.to_owned(),
            contents,
        };
        let usr = vec![
            entry("lib", None),
            entry("lib/name", Some(name.into())),
            entry("lib/same", Some(vec![7; 1_000_000])),
        ];
        Offer::new(name, "some options", files, usr).unwrap()
    }

    #[test]
    fn old_versions_make_room() {
        let large = |byte: u8| Version {
            usr: vec![Entry {
                path: "large".to_owned(),
                contents: Some(vec![byte; 40 << 20]),
            }],
            ..version("large", None).version
        };
        let versions = [large(1), large(1), large(2), large(3)];
        // 128 MB.
        assert_eq!(fitting(&versions, 32768, 1 << 30), 3);
        assert_eq!(fitting(&versions[..1], 32768, 1 << 30), 1);

        // What starts with the kernel isn't shared, and has a partition of its own.
        let starts_large = || Version {
            files: vec![("kwin".to_owned(), vec![1; 40 << 20])],
            ..version("large", None).version
        };
        let versions = [
            starts_large(),
            starts_large(),
            starts_large(),
            starts_large(),
        ];
        assert_eq!(fitting(&versions, 32768, 128 << 20), 3);
        assert_eq!(fitting(&versions, 32768, 1 << 20), 1);
    }

    fn setup(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let limine = crate::limine(&crate::root().join("target")).unwrap();
        let path = std::env::temp_dir().join(format!("minux-{}-{name}.img", std::process::id()));
        let _ = fs::remove_file(&path);
        (path, limine)
    }

    fn titles(path: &Path) -> Vec<String> {
        let title = |v: Version| v.entry.lines().next().unwrap()[1..].to_owned();
        read(path).unwrap().into_iter().map(title).collect()
    }

    #[test]
    fn keeps_a_few() {
        let (path, limine) = setup("keeps");
        let add = |name| install(&path, version(name, None), &limine, "serial: yes\n").unwrap();
        for name in ["a", "b", "c", "d"] {
            add(name);
        }
        assert_eq!(titles(&path), ["d", "c", "b"]);
        // Nothing changes.
        let file = || std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap());
        let before = file();
        add("d");
        assert_eq!(file(), before);
        // An older one goes first again.
        add("b");
        assert_eq!(titles(&path), ["b", "d", "c"]);

        // They are still what they were.
        for (found, name) in read(&path).unwrap().iter().zip(["b", "d", "c"]) {
            let expected = version(name, None).version;
            assert_eq!(found.id, expected.id);
            assert_eq!(found.entry, expected.entry);
            assert_eq!(found.files, expected.files);
            let contents = |v: &Version| -> Vec<_> {
                let both = |e: &Entry| (e.path.clone(), e.contents.clone());
                v.usr.iter().map(both).collect()
            };
            assert!(contents(found) == contents(&expected));
        }
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn takes_only_signed_updates() {
        let (path, limine) = setup("signed");
        // Only for this test.
        let (private, other) = ([1; 32], [2; 32]);
        let public = signed::public_key(&private);
        let sign = |name: &str, number, private| {
            let new = version(name, Some(public));
            let statement = Statement {
                title: name,
                number,
                hash: new.hash,
            };
            let signature = statement.sign(private).unwrap();
            new.with_signature(signature)
        };
        let add = |new| install(&path, new, &limine, "");
        let refused = |new, why: &str| {
            let before = fs::metadata(&path)
                .ok()
                .map(|data| data.modified().unwrap());
            let error = add(new).unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
            let after = fs::metadata(&path)
                .ok()
                .map(|data| data.modified().unwrap());
            assert_eq!(before, after);
        };
        // No mistake, but it changes nothing either.
        let older = |new| {
            let before = fs::read(&path).unwrap();
            add(new).unwrap();
            assert!(fs::read(&path).unwrap() == before);
        };
        // Also at the start, a distro with a key must be signed with that.
        refused(version("a", Some(public)), "it isn't signed.");
        refused(sign("a", 1, &other), "with the key");
        add(sign("a", 10, &private)).unwrap();
        refused(version("b", Some(public)), "it isn't signed.");
        refused(version("b", None), "it isn't signed.");
        refused(sign("b", 20, &other), "with the key");
        let theirs = version("b", Some(signed::public_key(&other)));
        let statement = Statement {
            title: "b",
            number: 20,
            hash: theirs.hash,
        };
        let signature = statement.sign(&other).unwrap();
        refused(theirs.with_signature(signature), "with the key");
        add(sign("b", 20, &private)).unwrap();
        // The older one isn't an update, but stays in the menu.
        older(sign("a", 10, &private));
        assert_eq!(titles(&path), ["b", "a"]);
        // Also after it left the menu.
        for (i, name) in ["c", "d", "e"].into_iter().enumerate() {
            add(sign(name, 30 + i as u64, &private)).unwrap();
        }
        older(sign("b", 20, &private));
        assert_eq!(titles(&path), ["e", "d", "c"]);

        // What was built here gets in without a signature, but that changes nothing for others.
        let trusted = read_trust(&path).unwrap();
        add(version("mine", None).from_here()).unwrap();
        assert_eq!(titles(&path), ["mine", "e", "d"]);
        assert_eq!(read_trust(&path).unwrap(), trusted);
        refused(version("b", None), "it isn't signed.");
        refused(sign("b", 50, &other), "with the key");
        older(sign("b", 20, &private));

        // A signed version can bring another key, and then only that one counts.
        let next = version("f", Some(signed::public_key(&other)));
        let statement = Statement {
            title: "f",
            number: 40,
            hash: next.hash,
        };
        let signature = statement.sign(&private).unwrap();
        add(next.with_signature(signature)).unwrap();
        refused(sign("g", 50, &private), "with the key");
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn leaves_out_damage() {
        let (path, limine) = setup("damage");
        let add = |name| install(&path, version(name, None), &limine, "").unwrap();
        add("first version");
        add("second version");
        // The contents of `lib/name`, which has a block of its own in the store.
        let file = File::options().read(true).write(true).open(&path).unwrap();
        let mut image = Image::new(file, STORE_START * SECTOR);
        let mut block = [0; ext2::BLOCK];
        let found = (0..disk::STORE_BLOCKS).find(|i| {
            ext2::Disk::read(&mut image, *i, &mut block).unwrap();
            block.starts_with(b"first version\0")
        });
        block[0] ^= 1;
        ext2::Disk::write(&mut image, found.unwrap(), &block).unwrap();
        assert_eq!(titles(&path), ["second version"]);
        // It still works for new ones.
        add("third version");
        assert_eq!(titles(&path), ["third version", "second version"]);
        fs::remove_file(&path).unwrap();
    }

    type DiskResult = std::result::Result<(), ext2::Broken>;

    /// A disk whose changes stay in memory. The power can go after a number of writes.
    #[derive(Clone)]
    struct Changed {
        disk: std::sync::Arc<File>,
        changes: std::collections::HashMap<u32, ext2::Block>,
        writes: usize,
        writes_left: usize,
    }

    impl ext2::Disk for &mut Changed {
        fn read(&mut self, block: u32, to: &mut ext2::Block) -> DiskResult {
            match self.changes.get(&block) {
                Some(found) => *to = *found,
                None => {
                    let place = u64::from(block) * ext2::BLOCK as u64;
                    let read = std::os::unix::fs::FileExt::read_exact_at;
                    read(&*self.disk, to, place).map_err(|_| ext2::Broken)?;
                }
            }
            Ok(())
        }

        fn write(&mut self, block: u32, from: &ext2::Block) -> DiskResult {
            self.writes_left = self.writes_left.checked_sub(1).ok_or(ext2::Broken)?;
            self.writes += 1;
            self.changes.insert(block, *from);
            Ok(())
        }

        fn flush(&mut self) -> DiskResult {
            Ok(())
        }
    }

    use std::cell::RefCell;
    use system_core::{
        machine::{Machine, Memory},
        protocol::Problem,
        recipe,
    };

    type Step<'a, T> =
        &'a mut dyn FnMut(&mut Machine<'_, &mut Changed>) -> std::result::Result<T, Problem>;

    /// Does something in the way the service `updates` does it.
    fn with_machine<T>(
        disk: &mut Changed,
        running: &str,
        f: Step<T>,
    ) -> std::result::Result<T, Problem> {
        let mut slots = vec![ext2::Slot::EMPTY; 256];
        let mut memory = Box::new(Memory::EMPTY);
        let (disk, mut filling) = (RefCell::new(disk), None);
        f(&mut Machine::open(
            &disk,
            &mut slots,
            &mut memory,
            &mut filling,
            running,
        )?)
    }

    /// Sends a version, like the command `system`.
    fn send(
        machine: &mut Machine<'_, &mut Changed>,
        new: &Offer,
        trust: Option<signed::Key>,
    ) -> std::result::Result<(), Problem> {
        machine.begin();
        let usr = new.version.usr.iter();
        let usr = usr.filter_map(|entry| entry.contents.as_ref());
        let files = new.version.files.iter();
        let files = files.filter(|(name, _)| name != RUNNING);
        for contents in files.clone().map(|(_, contents)| contents).chain(usr) {
            let file = store::make::measure(contents).0;
            if !machine.has(&file.hash)? {
                machine.add(file.size)?;
                for part in contents.chunks(1 << 16) {
                    machine.part(part)?;
                }
                assert_eq!(machine.end()?, file);
            }
        }
        let files = files.map(|(name, contents)| (&**name, store::make::measure(contents).0));
        let digest = format!("sha256:{}", "0f".repeat(32));
        let mut text = String::new();
        let image = ("example.com/a:b", &*digest);
        let signature = new.signature.as_deref().unwrap_or_default();
        recipe::write(&mut text, "some options", image, trust, files, signature).unwrap();
        machine.commit(&text)
    }

    /// The titles of all versions. Fails if any file isn't what it was.
    fn check_all(disk: &mut Changed, offers: &[Offer]) -> Vec<String> {
        let mut status = String::new();
        let running = &offers[0].version.id;
        with_machine(disk, running, &mut |machine| {
            status.clear();
            machine.status(&mut status)
        })
        .unwrap();
        let mut first = [0; ext2::BLOCK];
        ext2::Disk::read(&mut &mut *disk, 0, &mut first).unwrap();
        struct Part<'a>(&'a mut Changed, u32);
        impl ext2::Disk for Part<'_> {
            fn read(&mut self, block: u32, to: &mut ext2::Block) -> DiskResult {
                (&mut *self.0).read(self.1 + block, to)
            }
            fn write(&mut self, _: u32, _: &ext2::Block) -> DiskResult {
                Err(ext2::Broken)
            }
            fn flush(&mut self) -> DiskResult {
                Ok(())
            }
        }
        let (start, count) = store::find_partition(&first).unwrap();
        let mut slots = vec![ext2::Slot::EMPTY; 256];
        let fs = ext2::Ext2::open(Part(disk, start), count, &mut slots).unwrap();
        let mut checked = vec![store::Slot::EMPTY; 64];
        let mut store = store::Store::new(fs, &mut checked);
        let titles: Vec<_> = status
            .lines()
            .filter_map(|line| line.strip_prefix("title "))
            .collect();
        for title in &titles {
            let offer = offers.iter().find(|offer| offer.title == **title).unwrap();
            for contents in offer.version.usr.iter().filter_map(|e| e.contents.as_ref()) {
                let mut found = vec![0; contents.len()];
                let file = store::make::measure(contents).0;
                disk::read_store(&mut store, &file, &mut found).unwrap();
                assert!(found == *contents, "{title}");
            }
        }
        titles.into_iter().map(str::to_owned).collect()
    }

    #[test]
    fn updates_from_inside() {
        let (path, limine) = setup("inside");
        let (private, other) = ([1; 32], [2; 32]);
        let public = signed::public_key(&private);
        let sign_with = |name: &str, number, private| {
            let new = version(name, Some(public));
            let statement = Statement {
                title: name,
                number,
                hash: new.hash,
            };
            let signature = statement.sign(private).unwrap();
            new.with_signature(signature)
        };
        let sign = |name, number| sign_with(name, number, &private);
        let offers: Vec<_> = [("a", 10), ("b", 20), ("c", 30), ("d", 40), ("e", 50)]
            .map(|(name, number)| sign(name, number))
            .into();
        install(&path, sign("a", 10), &limine, "serial: yes\n").unwrap();
        let running = &*offers[0].version.id;
        let start = Changed {
            disk: File::open(&path).unwrap().into(),
            changes: Default::default(),
            writes: 0,
            writes_left: usize::MAX,
        };

        // Whatever a bad update does, it doesn't change what starts.
        let mut disk = start.clone();
        for (bad, why) in [
            (version("b", Some(public)), Problem::BadSignature),
            (sign_with("b", 20, &other), Problem::Untrusted),
            (sign("b", 9), Problem::Older),
            (
                version("b", None).with_signature(offers[1].signature.clone().unwrap()),
                Problem::Different,
            ),
        ] {
            // The disk trusts a key already, so nobody can bring another one.
            let trust = Some(signed::public_key(&other));
            let result = with_machine(&mut disk, running, &mut |m| send(m, &bad, trust));
            assert_eq!(result, Err(why));
            assert_eq!(check_all(&mut disk, &offers), ["a"]);
        }
        let result = with_machine(&mut disk, "unknown", &mut |m| send(m, &offers[1], None));
        assert_eq!(result, Err(Problem::TooOld));

        // Whenever the power goes, the disk has all of the old or all of the new.
        let mut whole = start.clone();
        with_machine(&mut whole, running, &mut |m| send(m, &offers[1], None)).unwrap();
        assert_eq!(check_all(&mut whole, &offers), ["b", "a"]);
        let count = whole.writes;
        // All of the last ones, which is where it matters.
        let tries = (0..count).filter(|i| i % 7 == 0 || i + 60 > count);
        let tries: Vec<_> = tries.collect();
        let cut_after = |writes: usize| {
            let mut cut = start.clone();
            cut.writes_left = writes;
            let result = with_machine(&mut cut, running, &mut |m| send(m, &offers[1], None));
            cut.writes_left = usize::MAX;
            let titles = check_all(&mut cut, &offers);
            assert!(titles == ["a"] || titles == ["b", "a"], "{titles:?}");
            assert!(result.is_err() || titles.len() == 2);
            // It works the next time, also if it's there already.
            with_machine(&mut cut, running, &mut |m| send(m, &offers[1], None)).unwrap();
            assert_eq!(check_all(&mut cut, &offers), ["b", "a"]);
            titles.len()
        };
        let found: std::collections::HashSet<_> = std::thread::scope(|scope| {
            let parts = tries.chunks(tries.len().div_ceil(4));
            let work = |part: &[usize]| part.iter().map(|i| cut_after(*i)).collect::<Vec<_>>();
            let threads: Vec<_> = parts.map(|part| scope.spawn(move || work(part))).collect();
            let results = threads
                .into_iter()
                .flat_map(|thread| thread.join().unwrap());
            results.collect()
        });
        assert_eq!(found.len(), 2);

        // The one that runs always stays, and can be the next one again.
        let mut disk = whole;
        for (i, titles) in [(2, vec!["c", "b", "a"]), (3, vec!["d", "c", "a"])] {
            with_machine(&mut disk, running, &mut |m| send(m, &offers[i], None)).unwrap();
            assert_eq!(check_all(&mut disk, &offers), titles);
        }
        let back = with_machine(&mut disk, running, &mut |m| m.choose(None)).unwrap();
        assert_eq!(back, running.as_bytes());
        assert_eq!(check_all(&mut disk, &offers), ["a", "d", "c"]);
        let id = &*offers[2].version.id;
        with_machine(&mut disk, running, &mut |m| m.choose(Some(id))).unwrap();
        assert_eq!(check_all(&mut disk, &offers), ["c", "a", "d"]);
        let gone = &*offers[1].version.id;
        let result = with_machine(&mut disk, running, &mut |m| m.choose(Some(gone)));
        assert_eq!(result, Err(Problem::NoVersion));

        // What it wrote is the same as from outside.
        let file = File::options().write(true).open(&path).unwrap();
        for (block, data) in &disk.changes {
            let place = u64::from(*block) * ext2::BLOCK as u64;
            std::os::unix::fs::FileExt::write_all_at(&file, data, place).unwrap();
        }
        for (found, i) in read(&path).unwrap().iter().zip([2, 0, 3]) {
            let expected = &offers[i].version;
            assert_eq!(found.id, expected.id);
            assert_eq!(found.entry, expected.entry);
            for (name, contents) in &expected.files {
                let same = found.files.iter().find(|(other, _)| other == name);
                assert!(same.unwrap().1 == *contents, "{name}");
            }
        }
        assert_eq!(titles(&path), ["c", "a", "d"]);
        // And it knows what the disk had from inside.
        install(&path, sign("x", 35), &limine, "").unwrap();
        assert_ne!(titles(&path)[0], "x");
        install(&path, sign("e", 50), &limine, "").unwrap();
        assert_eq!(titles(&path), ["e", "c", "a"]);
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn trusts_a_key_from_inside() {
        let (path, limine) = setup("trust");
        install(&path, version("a", None), &limine, "").unwrap();
        let (private, other) = ([1; 32], [2; 32]);
        let sign = |name: &str, number, private| {
            let new = version(name, Some(signed::public_key(private)));
            let statement = Statement {
                title: name,
                number,
                hash: new.hash,
            };
            let signature = statement.sign(private).unwrap();
            new.with_signature(signature)
        };
        let offers = [
            version("a", None),
            sign("b", 1, &private),
            sign("c", 2, &other),
        ];
        let mut disk = Changed {
            disk: File::open(&path).unwrap().into(),
            changes: Default::default(),
            writes: 0,
            writes_left: usize::MAX,
        };
        let running = &*offers[0].version.id;
        let key = Some(signed::public_key(&private));
        let mut add =
            |i: usize, trust| with_machine(&mut disk, running, &mut |m| send(m, &offers[i], trust));
        assert_eq!(add(1, None), Err(Problem::NoKey));
        assert_eq!(add(2, key), Err(Problem::Untrusted));
        assert_eq!(add(1, key), Ok(()));
        let theirs = Some(signed::public_key(&other));
        assert_eq!(add(2, theirs), Err(Problem::Untrusted));
        assert_eq!(check_all(&mut disk, &offers), ["b", "a"]);
        fs::remove_file(&path).unwrap();
    }
}
