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
use blake2::Blake2b512;
use sha2::{Digest, Sha256};
use signed::Statement;
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    process::Command,
    sync::Mutex,
};
use store::list;

/// How many to keep. The one from before the last change may be the last that worked, but
/// it can also take two tries to notice that.
const KEPT: usize = 3;

const SECTOR: u64 = 512;
/// The bootloader has its own code before this.
const BOOT_START: u64 = 2048;
/// 1 GB. The disk only takes up what is in use.
const BOOT_SECTORS: u64 = 1 << 21;
const STORE_START: u64 = BOOT_START + BOOT_SECTORS;
const STORE_SECTORS: u64 = disk::STORE_BLOCKS as u64 * ext2::BLOCK as u64 / SECTOR;

const MENU: &str = "limine.conf";
const LIST: &str = crate::USR_LIST;
/// A version's signature and the key for the next one, beside its other files.
const SIGNATURE: &str = "signature";
const KEY: &str = "key";
/// Which key the disk trusts, and the number of the newest version that it ever had.
/// Disks without this file take everything.
const TRUST: &str = "trust";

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
    version: Version,
}

impl Offer {
    pub fn with_signature(mut self, signature: String) -> Self {
        self.signature = Some(signature);
        self
    }

    /// Whether a disk takes this as its newest version, and what it trusts after that.
    fn check(&self, trust: Option<Trust>) -> Result<Option<Trust>> {
        let trust = match (trust, self.key) {
            (Some(trust), _) => trust,
            // Whoever starts with a distro has to trust it once.
            (None, Some(key)) => Trust { key, newest: 0 },
            (None, None) if self.signature.is_some() => {
                return Err("the image is signed, but has no public key".into());
            }
            (None, None) => return Ok(None),
        };
        let key = signed::to_hex(&trust.key);
        let refuse = |why: &dyn std::fmt::Display| {
            format!("didn't take {:?}: {why}. The key is {key}", self.title)
        };
        let signature = self.signature.as_deref();
        let signature = signature.ok_or_else(|| refuse(&"it isn't signed"))?;
        let (newest, title) = (trust.newest, &self.title);
        let statement = Statement::check(signature, &trust.key, newest, title, &self.hash);
        Ok(Some(Trust {
            // The old key vouches for the next one.
            key: self.key.unwrap_or(trust.key),
            newest: statement.map_err(|refusal| refuse(&refusal))?.number,
        }))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Trust {
    key: signed::Key,
    newest: u64,
}

impl Trust {
    fn parse(text: &str) -> Option<Self> {
        let (key, newest) = text.trim_end().split_once('\n')?;
        Some(Self {
            key: signed::from_hex(key.strip_prefix("key ")?)?,
            newest: newest.strip_prefix("newest ")?.parse().ok()?,
        })
    }

    fn text(&self) -> String {
        let key = signed::to_hex(&self.key);
        format!("key {key}\nnewest {}\n", self.newest)
    }
}

impl Offer {
    /// The kernel must be the first file. Then come the modules, and after those, files
    /// that are only there for people.
    pub fn new(
        title: &str,
        options: &str,
        mut files: Vec<(String, Vec<u8>)>,
        modules: usize,
        usr: Vec<Entry>,
        key: Option<signed::Key>,
    ) -> Result<Self> {
        let list = files.iter_mut().find(|(name, _)| name == LIST);
        list.ok_or("a version needs a list")?.1 = disk::list(&usr)?.into();
        if let Some(key) = key {
            files.push((KEY.to_owned(), key.into()));
        }
        let mut id = Sha256::new().chain_update(options);
        for (name, contents) in &files {
            id.update(format!("\n{name} {}\n", contents.len()));
            id.update(contents);
        }
        let hash: [u8; 32] = id.finalize().into();
        let id = hex(&hash[..8]);
        let named: Vec<_> = files[..=modules]
            .iter()
            .map(|(name, contents)| (name.as_str(), hex(&Blake2b512::digest(contents))))
            .collect();
        Ok(Self {
            title: title.to_owned(),
            hash,
            key,
            signature: None,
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
pub fn entry(title: &str, directory: &str, options: &str, files: &[(&str, String)]) -> String {
    let path = |(name, hash): &(&str, String)| {
        let mark = if hash.is_empty() { "" } else { "#" };
        format!("boot():/{directory}/{name}{mark}{hash}")
    };
    let mut text = format!(
        "/{title}\n    protocol: limine\n    path: {}\n",
        path(&files[0])
    );
    if !options.is_empty() {
        text += &format!("    cmdline: {options}\n");
    }
    for file in &files[1..] {
        text += &format!(
            "    module_path: {}\n    module_string: {}\n",
            path(file),
            file.0
        );
    }
    text
}

/// Puts a version first in the boot menu. If it's there already, nothing changes. The
/// `settings` go before the menu. Returns how many versions there are.
///
/// It writes a whole new disk, which replaces the old one at the very end. So stopping it
/// halfway does no harm. A disk that trusts a key only takes what [`Offer::check`] allows.
pub fn install(
    path: &Path,
    new: Offer,
    limine: &Path,
    settings: impl Fn(usize) -> String,
) -> Result<usize> {
    // Most of the time nothing changed. The rest takes a lot longer than this.
    if let Ok((menu, count)) = read_menu(path)
        && menu.starts_with(&settings(count))
        && ids(&menu).next().is_some_and(|id| id == new.version.id)
    {
        return Ok(count);
    }
    let trust = match path.exists() {
        true => read_trust(path)?,
        false => None,
    };
    let trust = new.check(trust)?;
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

    let unfinished = path.with_extension("img.new");
    write(
        &unfinished,
        &versions,
        &settings(versions.len()),
        limine,
        trust,
    )?;
    fs::rename(&unfinished, path)?;
    Ok(versions.len())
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
    if let Some(trust) = trust {
        put(&root, TRUST, trust.text().as_bytes())?;
    }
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

/// The text of the boot menu, and how many versions it has.
fn read_menu(path: &Path) -> Result<(String, usize)> {
    let boot = fatfs::FileSystem::new(Part::new(File::open(path)?), fatfs::FsOptions::new())?;
    let mut menu = String::new();
    boot.root_dir().open_file(MENU)?.read_to_string(&mut menu)?;
    let count = ids(&menu).count();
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

/// The versions that a part of the menu is for.
fn ids(menu: &str) -> impl Iterator<Item = &str> {
    let paths = menu.split("path: boot():/versions/").skip(1);
    // Only the kernel's path starts like that. Those of the modules have more before it.
    let is_kernel = |path: &&str| {
        path.split_once('/')
            .is_some_and(|(_, rest)| rest.starts_with("kernel"))
    };
    paths
        .filter(is_kernel)
        .filter_map(|path| Some(path.split_once('/')?.0))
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

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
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
            file("license.txt", b"for people"),
        ];
        let entry = |path: &str, contents: Option<Vec<u8>>| Entry {
            path: path.to_owned(),
            contents,
        };
        let usr = vec![
            entry("lib", None),
            entry("lib/name", Some(name.into())),
            entry("lib/same", Some(vec![7; 1_000_000])),
        ];
        Offer::new(name, "some options", files, 1, usr, key).unwrap()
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
        let add =
            |name| install(&path, version(name, None), &limine, |n| format!("# {n}")).unwrap();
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
        let add = |new| install(&path, new, &limine, |_| String::new());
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
        refused(sign("a", 10, &private), "older");
        assert_eq!(titles(&path), ["b", "a"]);
        // Also after it left the menu.
        for (i, name) in ["c", "d", "e"].into_iter().enumerate() {
            add(sign(name, 30 + i as u64, &private)).unwrap();
        }
        refused(sign("b", 20, &private), "older");
        assert_eq!(titles(&path), ["e", "d", "c"]);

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
        let add = |name| install(&path, version(name, None), &limine, |_| String::new()).unwrap();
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
}
