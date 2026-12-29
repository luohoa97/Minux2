//! Disks for the virtual machine.

use crate::Result;
use ext2::{BLOCK, Block, Broken, Disk, Ext2, Label, Slot};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::FileExt,
    path::Path,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

/// 256 MB. It only takes up what Minux writes.
const BLOCKS: u32 = 65536;

struct Image(File);

fn place(block: u32) -> u64 {
    u64::from(block) * BLOCK as u64
}

impl Disk for Image {
    fn read(&mut self, block: u32, data: &mut Block) -> std::result::Result<(), Broken> {
        self.0.read_exact_at(data, place(block)).map_err(|_| Broken)
    }

    fn write(&mut self, block: u32, data: &Block) -> std::result::Result<(), Broken> {
        self.0.write_all_at(data, place(block)).map_err(|_| Broken)
    }

    fn flush(&mut self) -> std::result::Result<(), Broken> {
        self.0.flush().map_err(|_| Broken)
    }
}

/// Makes a disk with an empty ext2 file system. There must be none yet.
pub fn create(path: &Path) -> Result<()> {
    // Only a finished one gets the name.
    let new = path.with_extension("img.new");
    format(&new, "minux")?;
    fs::rename(new, path)?;
    Ok(())
}

/// A file for `/usr`, or a directory if it has no contents.
pub struct Entry {
    pub path: String,
    pub contents: Option<Vec<u8>>,
}

/// Makes the disk with the contents of `/usr`, in place of an older one. Returns the list
/// for the file service. Directories must come before what is in them.
pub fn create_system(path: &Path, entries: &[Entry]) -> Result<String> {
    let new = path.with_extension("img.new");
    let image = format(&new, store::LABEL)?;
    let mut slots = vec![Slot::EMPTY; 256];
    let failed = |problem| format!("can't write {}: {problem:?}", new.display());
    let mut disk = Ext2::open(image, BLOCKS, &mut slots).map_err(failed)?;
    let mut list = store::list::START.to_owned();
    for Entry { path, contents } in entries {
        if path.contains('\n') {
            return Err(format!("the list can't have a file called {path:?}").into());
        }
        list += &match contents {
            None => format!("directory {path}\n"),
            Some(contents) => {
                let file = store::make::add(&mut disk, contents).map_err(failed)?;
                let hash = store::digits(&file.hash);
                format!("file {} {} {path}\n", str::from_utf8(&hash)?, file.size)
            }
        };
    }
    disk.settle(0).map_err(failed)?;
    fs::rename(&new, path)?;
    Ok(list)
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

fn format(path: &Path, name: &str) -> Result<Image> {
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
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)?;
    file.set_len(place(BLOCKS))?;
    let mut image = Image(file);
    ext2::format(&mut image, BLOCKS, &label)
        .map_err(|Broken| format!("can't write {}", path.display()))?;
    Ok(image)
}

/// Has Linux's own tool look for mistakes, if this computer has it. After a crash, some
/// space can still be taken. That's all the tool may find then, and it frees that.
pub fn check(path: &Path, crashed: bool) -> Result<()> {
    let (options, allowed) = if crashed { ("-fp", 1) } else { ("-fn", 0) };
    let Ok(run) = Command::new("e2fsck").arg(options).arg(path).output() else {
        return Ok(());
    };
    match run.status.code() {
        Some(code) if code <= allowed => Ok(()),
        _ => Err(format!("e2fsck: {}", String::from_utf8_lossy(&run.stdout)).into()),
    }
}
