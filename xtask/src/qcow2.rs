//! QEMU's own format for disks, version 3. A file has only the parts of the disk that were
//! written, whatever it gets copied to. See `docs/interop/qcow2.rst` in QEMU.
//!
//! QEMU changes these files itself. This only makes new ones, and reads them.

use crate::Result;
use ext2::{BLOCK, Block, Broken};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
};

const MAGIC: u32 = u32::from_be_bytes(*b"QFI\xfb");
const VERSION: u32 = 3;
/// What QEMU uses too.
const CLUSTER_BITS: u32 = 16;
const CLUSTER: usize = 1 << CLUSTER_BITS;
const IN_CLUSTER: u32 = (CLUSTER / BLOCK) as u32;
/// How many clusters a table of the second level is for.
const ENTRIES: u64 = CLUSTER as u64 / 8;
/// How many clusters a block of counters is for. Each has 16 bits.
const COUNTERS: u64 = CLUSTER as u64 / 2;
const HEADER: usize = 104;
/// Says that nothing else uses that cluster, so QEMU can write to it.
const OWN: u64 = 1 << 63;
const PLACE: u64 = 0x00ff_ffff_ffff_fe00;

/// A disk in memory, which only has the blocks that aren't zeros.
#[derive(Clone, PartialEq, Eq)]
pub struct Blocks {
    pub count: u32,
    data: BTreeMap<u32, Box<Block>>,
}

impl Blocks {
    pub fn new(count: u32) -> Self {
        Self {
            count,
            data: BTreeMap::new(),
        }
    }

    fn put(&mut self, block: u32, data: &[u8]) {
        if data.iter().all(|byte| *byte == 0) {
            self.data.remove(&block);
        } else {
            let data = Box::new(data.try_into().expect("it's a whole block"));
            self.data.insert(block, data);
        }
    }

    /// Reads a file that has the disk as it is.
    pub fn read_raw(mut file: &File) -> Result<Self> {
        let count = file.metadata()?.len() / BLOCK as u64;
        let mut blocks = Self::new(count.try_into()?);
        let mut data = [0; BLOCK];
        file.seek(SeekFrom::Start(0))?;
        for i in 0..blocks.count {
            file.read_exact(&mut data)?;
            blocks.put(i, &data);
        }
        Ok(blocks)
    }

    /// Writes the disk as it is. What is zero takes no room if the file is new.
    pub fn write_raw(&self, mut file: &File) -> Result<()> {
        file.set_len(u64::from(self.count) * BLOCK as u64)?;
        for (i, data) in &self.data {
            file.seek(SeekFrom::Start(u64::from(*i) * BLOCK as u64))?;
            file.write_all(&data[..])?;
        }
        Ok(())
    }

    /// Writes an image to an empty file.
    pub fn write(&self, file: &File) -> Result<()> {
        let size = u64::from(self.count) * BLOCK as u64;
        let mut used: Vec<u32> = self.data.keys().map(|block| block / IN_CLUSTER).collect();
        used.dedup();
        let tables = size.div_ceil(CLUSTER as u64).div_ceil(ENTRIES);
        if tables > ENTRIES {
            return Err("the disk is too large".into());
        }
        // The header, the list of blocks with counters, those, the table of the first level,
        // those of the second one, and then what is on the disk.
        let mut counters = 1;
        let total = |counters: u64| 3 + counters + tables + used.len() as u64;
        while total(counters) > counters * COUNTERS {
            counters += 1;
        }
        let place = |cluster: u64| cluster * CLUSTER as u64;
        let first = 2 + counters;
        let data = first + 1 + tables;

        let mut out = BufWriter::new(file);
        let mut header = Vec::with_capacity(CLUSTER);
        header.extend(MAGIC.to_be_bytes());
        header.extend(VERSION.to_be_bytes());
        header.extend([0; 12]); // no other file behind this one
        header.extend(CLUSTER_BITS.to_be_bytes());
        header.extend(size.to_be_bytes());
        header.extend([0; 4]); // not encrypted
        header.extend((tables as u32).to_be_bytes());
        header.extend(place(first).to_be_bytes());
        header.extend(place(1).to_be_bytes());
        header.extend(1_u32.to_be_bytes());
        header.extend([0; 12]); // no snapshots
        header.extend([0; 24]); // no special features
        header.extend(4_u32.to_be_bytes()); // 1 << 4 bits for each counter
        header.extend((HEADER as u32).to_be_bytes());
        assert_eq!(header.len(), HEADER);
        put_cluster(&mut out, header)?;
        put_table(&mut out, (0..counters).map(|i| place(2 + i)))?;
        for i in 0..counters {
            let there = total(counters).saturating_sub(i * COUNTERS).min(COUNTERS);
            put_cluster(&mut out, [0, 1].repeat(there as usize))?;
        }
        put_table(&mut out, (0..tables).map(|i| place(first + 1 + i) | OWN))?;
        let places: BTreeMap<u64, u64> = (used.iter().map(|cluster| u64::from(*cluster)))
            .zip((data..).map(|cluster| place(cluster) | OWN))
            .collect();
        for i in 0..tables {
            let clusters = i * ENTRIES..(i + 1) * ENTRIES;
            let entries = clusters.map(|cluster| places.get(&cluster).copied().unwrap_or(0));
            put_table(&mut out, entries)?;
        }
        for cluster in used {
            for i in 0..IN_CLUSTER {
                let block = self.data.get(&(cluster * IN_CLUSTER + i));
                out.write_all(block.map_or(&[0; BLOCK][..], |data| &data[..]))?;
            }
        }
        out.flush()?;
        Ok(())
    }

    /// Reads an image that [`Self::write`] made, also after QEMU changed it.
    pub fn read(file: &File) -> Result<Self> {
        let length = file.metadata()?.len();
        let read = |place: u64, size: usize| -> Result<Vec<u8>> {
            let mut data = vec![0; size];
            let mut file = file;
            file.seek(SeekFrom::Start(place))?;
            // The last cluster can be shorter.
            let there = length.saturating_sub(place).min(size as u64) as usize;
            file.read_exact(&mut data[..there])?;
            Ok(data)
        };
        let header = read(0, HEADER)?;
        let get32 = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap());
        let get64 = |at: usize| u64::from_be_bytes(header[at..at + 8].try_into().unwrap());
        // It may have been in use, which only says that its counters can be wrong.
        let known = get32(0) == MAGIC
            && get32(4) == VERSION
            && get64(8) == 0
            && get32(20) == CLUSTER_BITS
            && get32(32) == 0
            && get64(72) & !1 == 0;
        if !known {
            return Err("this disk isn't one from `cargo xtask run`".into());
        }
        let table = |place: u64, count: usize| -> Result<Vec<u64>> {
            let data = read(place, 8 * count)?;
            let (entries, _) = data.as_chunks::<8>();
            Ok(entries.iter().map(|e| u64::from_be_bytes(*e)).collect())
        };
        let mut blocks = Self::new((get64(24) / BLOCK as u64).try_into()?);
        for (i, second) in (0..).zip(table(get64(40), get32(36) as usize)?) {
            if second & PLACE == 0 {
                continue;
            }
            for (j, entry) in (0..).zip(table(second & PLACE, ENTRIES as usize)?) {
                if entry & 1 << 62 != 0 {
                    return Err("this disk has compressed parts".into());
                }
                // The last bit says that it's all zeros, whatever is there.
                if entry & PLACE == 0 || entry & 1 != 0 {
                    continue;
                }
                let first = (i * ENTRIES + j) as u32 * IN_CLUSTER;
                let data = read(entry & PLACE, CLUSTER)?;
                for (block, data) in (first..).zip(data.chunks(BLOCK)) {
                    blocks.put(block, data);
                }
            }
        }
        Ok(blocks)
    }
}

impl ext2::Disk for &mut Blocks {
    fn read(&mut self, block: u32, data: &mut Block) -> std::result::Result<(), Broken> {
        if block >= self.count {
            return Err(Broken);
        }
        *data = self.data.get(&block).map_or([0; BLOCK], |data| **data);
        Ok(())
    }

    fn write(&mut self, block: u32, data: &Block) -> std::result::Result<(), Broken> {
        if block >= self.count {
            return Err(Broken);
        }
        self.put(block, data);
        Ok(())
    }

    fn flush(&mut self) -> std::result::Result<(), Broken> {
        Ok(())
    }
}

fn put_table(out: &mut impl Write, entries: impl Iterator<Item = u64>) -> Result<()> {
    put_cluster(out, entries.flat_map(u64::to_be_bytes).collect())
}

fn put_cluster(out: &mut impl Write, mut data: Vec<u8>) -> Result<()> {
    assert!(data.len() <= CLUSTER);
    data.resize(CLUSTER, 0);
    Ok(out.write_all(&data)?)
}

/// Whether this is the name of such an image.
pub fn is_name(path: &Path) -> bool {
    path.extension().is_some_and(|end| end == "qcow2")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk;
    use std::{fs, process::Command};

    /// Runs one of QEMU's tools, if this computer has it.
    fn qemu_img(arguments: &[&str]) {
        if let Ok(run) = Command::new("qemu-img").args(arguments).output() {
            let text = String::from_utf8_lossy(&run.stdout);
            assert!(run.status.success(), "{text}");
        }
    }

    #[test]
    fn an_old_disk_moves_with_everything() {
        let directory = std::env::temp_dir().join(format!("minux-move-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let name = |name: &str| directory.join(name);
        let (old, new, raw) = (name("disk.img"), name("disk.qcow2"), name("raw"));
        disk::create_old(&old).unwrap();
        disk::add_old_home(&old).unwrap();
        let before = fs::read(&old).unwrap();
        disk::move_old(&old, &new).unwrap();
        assert!(fs::read(&old).unwrap() == before, "the old one changed");

        let blocks = Blocks::read(&File::open(&new).unwrap()).unwrap();
        assert_eq!(blocks.count, 48 << 15);
        // It doesn't take the room that it promises.
        assert!(fs::metadata(&new).unwrap().len() < 20 << 20);
        let text = b"from before\n";
        assert!(blocks.data.values().any(|data| data.starts_with(text)));
        disk::check(&new, false).unwrap();

        // QEMU sees the same.
        qemu_img(&["check", new.to_str().unwrap()]);
        let paths = [new.to_str().unwrap(), raw.to_str().unwrap()];
        qemu_img(&["convert", "-O", "raw", paths[0], paths[1]]);
        if raw.exists() {
            for (block, data) in &blocks.data {
                use std::os::unix::fs::FileExt;
                let mut found = [0; BLOCK];
                let place = u64::from(*block) * BLOCK as u64;
                let file = File::open(&raw).unwrap();
                file.read_exact_at(&mut found, place).unwrap();
                assert!(found == **data, "block {block}");
            }
            qemu_img(&["compare", paths[0], paths[1]]);
            // And this reads what QEMU writes.
            let again = name("again.qcow2");
            qemu_img(&["convert", "-O", "qcow2", paths[1], again.to_str().unwrap()]);
            assert!(Blocks::read(&File::open(again).unwrap()).unwrap() == blocks);
        }
        fs::remove_dir_all(directory).unwrap();
    }
}
