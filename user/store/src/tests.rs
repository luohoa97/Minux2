use crate::{
    File, LABEL, PARTITION_KIND, Slot, Store, digits,
    fill::{Filling, find, sweep},
    find_partition,
    list::{self, Damaged, Entry, START},
    make::{add, measure},
};
use ext2::{BLOCK, Block, Broken, Disk, Ext2, Label, Problem};
use std::{cell::RefCell, format, rc::Rc, string::String, vec, vec::Vec};

const BLOCKS: u32 = 2048;

#[derive(Clone)]
struct Fake(Rc<RefCell<Vec<u8>>>);

impl Disk for Fake {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        data.copy_from_slice(&self.0.borrow()[block as usize * BLOCK..][..BLOCK]);
        Ok(())
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        self.0.borrow_mut()[block as usize * BLOCK..][..BLOCK].copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Broken> {
        Ok(())
    }
}

fn open(disk: &Fake) -> Ext2<'static, Fake> {
    Ext2::open(disk.clone(), BLOCKS, vec![ext2::Slot::EMPTY; 96].leak()).unwrap()
}

/// A disk with these files.
fn disk_with(files: &[&[u8]]) -> (Fake, Vec<File>) {
    let mut disk = Fake(Rc::new(RefCell::new(vec![0; BLOCKS as usize * BLOCK])));
    let label = Label {
        name: LABEL,
        id: [7; 16],
        time: 0,
        inodes: ext2::INODES,
    };
    ext2::format(&mut disk, BLOCKS, &label).unwrap();
    let mut fs = open(&disk);
    let files = files.iter().map(|f| add(&mut fs, f).unwrap()).collect();
    (disk, files)
}

fn store(disk: &Fake, slots: usize) -> Store<'static, Fake> {
    Store::new(open(disk), vec![Slot::EMPTY; slots].leak())
}

/// No two blocks are the same.
fn contents(size: usize) -> Vec<u8> {
    (0..size)
        .map(|i| ((i * 7 + i / BLOCK) % 251) as u8)
        .collect()
}

fn read(
    store: &mut Store<Fake>,
    file: &File,
    offset: usize,
    length: usize,
) -> Result<Vec<u8>, Problem> {
    let mut all = Vec::new();
    let copy = |at: usize, part: &[u8]| {
        assert_eq!(at, all.len());
        all.extend(part);
    };
    let count = store.read(file, offset as u64, length, copy)?;
    assert_eq!(count, all.len());
    Ok(all)
}

/// `fsverity digest` gives these, too.
#[test]
fn hashes_are_those_of_fs_verity() {
    let hash = |contents: &[u8]| String::from_utf8(digits(&measure(contents).0.hash).into());
    let cases: [(&[u8], _); 3] = [
        (
            b"",
            "3d248ca542a24fc62d1c43b916eae5016878e2533c88238480b26128a1f1af95",
        ),
        (
            b"hello\n",
            "9c76eecc7b76fcb46199cb27b90cf59a660e10575bb0412128905129d5b1c2aa",
        ),
        (
            &contents(129 * BLOCK + 5),
            "41bf85860f30acf7261a3f50640485c323a0324cf8d047fbd4ae6d5bf59e74b2",
        ),
    ];
    for (contents, expected) in cases {
        assert_eq!(hash(contents).unwrap(), expected);
    }
}

#[test]
fn files_come_back() {
    // Around where another level begins.
    let sizes = [
        0,
        1,
        4095,
        4096,
        4097,
        128 * BLOCK,
        128 * BLOCK + 1,
        700_000,
    ];
    let all: Vec<_> = sizes.map(contents).into();
    let all: Vec<&[u8]> = all.iter().map(Vec::as_slice).collect();
    let (disk, files) = disk_with(&all);
    // With one slot, nothing it checked is there for the next block.
    for slots in [1, 2, 64] {
        let mut store = store(&disk, slots);
        for (file, contents) in files.iter().zip(&all) {
            assert_eq!(file.size, contents.len() as u64);
            assert_eq!(read(&mut store, file, 0, usize::MAX).unwrap(), *contents);
            for (offset, length) in [(0, 10), (4090, 12), (100, 9000), (524_287, 2)] {
                let end = contents.len().min(offset + length);
                let expected = contents.get(offset..end).unwrap_or_default();
                let part = read(&mut store, file, offset, length).unwrap();
                assert_eq!(part, expected, "{offset} {length}");
            }
        }
        assert_eq!(store.take_damaged(), None);
    }
}

#[test]
fn the_same_contents_are_there_once() {
    let one = contents(100_000);
    let (disk, files) = disk_with(&[&one]);
    let mut fs = open(&disk);
    let before = disk.0.borrow().clone();
    assert_eq!(add(&mut fs, &one).unwrap(), files[0]);
    assert!(before == *disk.0.borrow());
}

/// Changes one bit in each block that a file has on the disk, one after the other.
#[test]
fn damage_never_gets_through() {
    let one = contents(130 * BLOCK + 9);
    let (_, tree) = measure(&one);
    let (disk, files) = disk_with(&[&one]);
    let file = &files[0];
    let find = |block: &[u8]| {
        let data = disk.0.borrow();
        let mut places = data.chunks(BLOCK).enumerate();
        let found = places.find(|(_, data)| data.starts_with(block));
        found.unwrap().0
    };
    let is_right = |i: usize| read(&mut store(&disk, 8), file, i * BLOCK, BLOCK).is_ok();
    let blocks = one.chunks(BLOCK).count();
    for (i, block) in one.chunks(BLOCK).enumerate().step_by(43) {
        let at = find(block) * BLOCK + 3;
        disk.0.borrow_mut()[at] ^= 1;
        for other in [0, i, blocks - 1] {
            assert_eq!(is_right(other), other != i, "{i} {other}");
        }
        disk.0.borrow_mut()[at] ^= 1;
    }
    // The hashes of the first 128 blocks, those of the rest, and those of these two.
    let affected = [(0..128), (128..blocks), (0..blocks)];
    for (block, affected) in tree.chunks(BLOCK).zip(affected) {
        // Any change in there counts, also one far from the hash that is needed.
        let at = find(block) * BLOCK + 4000;
        disk.0.borrow_mut()[at] ^= 1;
        for i in [0, 127, 128, blocks - 1] {
            assert_eq!(is_right(i), !affected.contains(&i), "{affected:?} {i}");
        }
        disk.0.borrow_mut()[at] ^= 1;
    }
    let mut store = store(&disk, 8);
    let wrong_size = File {
        size: file.size - 1,
        ..*file
    };
    assert_eq!(read(&mut store, &wrong_size, 0, 1), Err(Problem::Damaged));
    assert_eq!(store.take_damaged(), Some(file.hash));
    let missing = measure(b"something else").0;
    assert_eq!(read(&mut store, &missing, 0, 1), Err(Problem::Damaged));
    // It still works for the rest.
    assert_eq!(read(&mut store, file, 5, 5).unwrap(), one[5..10]);
}

#[test]
fn lists() {
    let hash = "3d248ca542a24fc62d1c43b916eae5016878e2533c88238480b26128a1f1af95";
    let good = format!("{START}directory a b\nfile {hash} 12 a b/c d\n");
    let good = good.as_bytes();
    let mut entries = list::entries(good);
    assert!(matches!(
        entries.next(),
        Some(Ok(Entry::Directory { path: b"a b" }))
    ));
    let Some(Ok(Entry::File {
        path,
        size,
        hash_at,
    })) = entries.next()
    else {
        panic!("no file");
    };
    assert!(entries.next().is_none());
    assert_eq!((path, size), (&b"a b/c d"[..], 12));
    let file = list::read_hash(good, hash_at, size).unwrap();
    assert_eq!(file.hash, measure(b"").0.hash);

    let bad = [
        String::new(),
        "minux files 2\n".into(),
        format!("{START}directory"),
        format!("{START}directory a"),
        format!("{START}\n"),
        format!("{START}link a b\n"),
        format!("{START}file {hash} 12\n"),
        format!("{START}file {hash} -1 a\n"),
        format!("{START}file {hash} 99999999999999999999 a\n"),
        format!("{START}file {} 1 a\n", &hash[1..]),
        format!("{START}file {} 1 a\n", hash.to_uppercase()),
    ];
    for list in bad {
        let entries: Vec<_> = list::entries(list.as_bytes()).collect();
        assert_eq!(entries.len(), 1, "{list:?}");
        assert!(matches!(entries[0], Err(Damaged)), "{list:?}");
    }
}

#[test]
fn partitions() {
    let mut first = [0; BLOCK];
    assert_eq!(find_partition(&first), None);
    first[510..512].copy_from_slice(&[0x55, 0xaa]);
    assert_eq!(find_partition(&first), None);
    // The second one.
    let entry = &mut first[462..478];
    entry[4] = PARTITION_KIND;
    entry[8..12].copy_from_slice(&4096u32.to_le_bytes());
    entry[12..].copy_from_slice(&800u32.to_le_bytes());
    assert_eq!(find_partition(&first), Some((512, 100)));
    // Not at the start of a block.
    first[470] = 1;
    assert_eq!(find_partition(&first), None);
}

#[test]
fn takes_parts_and_removes_files() {
    let (disk, _) = disk_with(&[]);
    let mut fs = open(&disk);
    let all: Vec<_> = [0, 1, 5000, 70_000, 600_000].map(contents).into();
    let free = |fs: &Ext2<Fake>| {
        let _ = fs;
        let sb = &disk.0.borrow()[1024..];
        u32::from_le_bytes(sb[12..16].try_into().unwrap())
    };
    fs.create(ext2::ROOT, b"files", true, 0).unwrap();
    let files: Vec<_> = all.iter().map(|c| add(&mut fs, c).unwrap()).collect();
    for (file, contents) in files.iter().zip(&all) {
        assert!(find(&mut fs, &file.hash).unwrap().is_some());
        let (file, contents) = (*file, contents.clone());
        assert!(read(&mut store(&disk, 8), &file, 0, contents.len()).unwrap() == contents);
    }
    // One that is there already doesn't take more room.
    let mut again = Filling::new(&mut fs, files[3].size).unwrap();
    for part in all[3].chunks(65536) {
        again.write(&mut fs, part).unwrap();
    }
    assert_eq!(again.finish(&mut fs), Ok(files[3]));
    // One that stops early, or is too long, never gets in.
    let size = files[3].size;
    let mut short = Filling::new(&mut fs, size).unwrap();
    short.write(&mut fs, &all[3][..65536]).unwrap();
    assert_eq!(short.write(&mut fs, &all[3]), Err(Problem::Damaged));
    assert_eq!(short.finish(&mut fs), Err(Problem::Damaged));

    fs.settle(0).unwrap();
    let before = free(&fs);
    let kept = files[1].hash;
    sweep(&mut fs, |hash| *hash == kept).unwrap();
    fs.settle(0).unwrap();
    for (i, file) in files.iter().enumerate() {
        assert_eq!(find(&mut fs, &file.hash).unwrap().is_some(), i == 1);
    }
    // All of the larger ones, their hashes, and what wasn't finished.
    assert!(free(&fs) > before + (5000 + 70_000 + 600_000 + 65536) / 4096);
    // They can come back.
    for contents in &all {
        add(&mut fs, contents).unwrap();
    }
    assert!(find(&mut fs, &files[4].hash).unwrap().is_some());
}
