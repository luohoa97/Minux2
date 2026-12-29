//! Disks for the virtual machine.

use crate::Result;
use ext2::{BLOCK, Block, Broken, Disk, Label};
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
    let mut id = [0; 16];
    File::open("/dev/urandom")?.read_exact(&mut id)?;
    // Marks it as a random UUID.
    id[6] = id[6] & 0x0f | 0x40;
    id[8] = id[8] & 0x3f | 0x80;
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let label = Label {
        name: "minux",
        id,
        time: u32::try_from(time)?,
    };
    // Only a finished one gets the name.
    let new = path.with_extension("img.new");
    let file = File::create(&new)?;
    file.set_len(place(BLOCKS))?;
    ext2::format(&mut Image(file), BLOCKS, &label)
        .map_err(|Broken| format!("can't write {}", new.display()))?;
    fs::rename(new, path)?;
    Ok(())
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
