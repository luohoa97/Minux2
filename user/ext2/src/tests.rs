use super::*;
use std::{
    boxed::Box, collections::BTreeMap, format, fs, process::Command, string::String, vec, vec::Vec,
};

/// A disk in memory that can stop working after some number of writes.
#[derive(Clone)]
pub(crate) struct Fake {
    pub(crate) data: Vec<u8>,
    pub(crate) writes: usize,
    pub(crate) limit: usize,
}

impl Disk for &mut Fake {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        data.copy_from_slice(&self.data[block as usize * BLOCK..][..BLOCK]);
        Ok(())
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        if self.writes == self.limit {
            return Err(Broken);
        }
        self.writes += 1;
        self.data[block as usize * BLOCK..][..BLOCK].copy_from_slice(data);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Broken> {
        Ok(())
    }
}

const LABEL: Label = Label {
    name: "test",
    id: *b"0123456789abcdef",
    time: 1_700_000_000,
    inodes: INODES,
};

pub(crate) fn new(blocks: u32) -> Fake {
    let mut disk = Fake {
        data: vec![0; blocks as usize * BLOCK],
        writes: 0,
        limit: usize::MAX,
    };
    super::format(&mut &mut disk, blocks, &LABEL).unwrap();
    disk
}

pub(crate) fn slots() -> Vec<Slot> {
    vec![Slot::EMPTY; 96]
}

/// Has Linux's own tool look for mistakes. Returns its exit code, or nothing if this
/// computer doesn't have it.
pub(crate) fn e2fsck(disk: &Fake, name: &str, options: &[&str]) -> Option<(i32, String)> {
    let path = std::env::temp_dir().join(format!("minux-ext2-{}-{name}", std::process::id()));
    fs::write(&path, &disk.data).unwrap();
    let run = Command::new("e2fsck").args(options).arg(&path).output();
    fs::remove_file(&path).unwrap();
    let run = run.ok()?;
    let text = String::from_utf8_lossy(&run.stdout).into_owned();
    Some((run.status.code().unwrap(), text))
}

pub(crate) fn assert_clean(disk: &Fake, name: &str) {
    if let Some((code, text)) = e2fsck(disk, name, &["-fn"]) {
        assert_eq!(code, 0, "{text}");
    }
}

pub(crate) fn find<D: Disk>(fs: &mut Ext2<D>, directory: u32, wanted: &[u8]) -> Option<u32> {
    try_find(fs, directory, wanted).unwrap()
}

fn try_find<D: Disk>(fs: &mut Ext2<D>, directory: u32, wanted: &[u8]) -> Result<Option<u32>> {
    let (mut place, mut name) = (0, [0; 255]);
    while let Some((inode, length)) = fs.next_entry(directory, &mut place, &mut name)? {
        if name[..length] == *wanted {
            return Ok(Some(inode));
        }
    }
    Ok(None)
}

pub(crate) fn read_all<D: Disk>(fs: &mut Ext2<D>, inode: u32) -> Vec<u8> {
    let size = fs.inode(inode).unwrap().size() as usize;
    let mut all = vec![0xee; size];
    let read = fs.read(inode, 0, size, |at, part| {
        all[at..][..part.len()].copy_from_slice(part)
    });
    assert_eq!(read, Ok(size));
    all
}

pub(crate) fn write_all<D: Disk>(
    fs: &mut Ext2<D>,
    inode: u32,
    offset: u64,
    data: &[u8],
) -> Result<()> {
    for (i, chunk) in data.chunks(16 * BLOCK).enumerate() {
        let at = offset + (i * 16 * BLOCK) as u64;
        let copy = |at: usize, part: &mut [u8]| part.copy_from_slice(&chunk[at..][..part.len()]);
        if fs.write(inode, at, chunk.len(), 1, copy)? < chunk.len() {
            return Err(Problem::Full);
        }
    }
    Ok(())
}

pub(crate) fn pattern(length: usize, seed: usize) -> Vec<u8> {
    (0..length)
        .map(|i| ((i * 31 + seed) ^ (i >> 9)) as u8)
        .collect()
}

/// Numbers that look random, and are the same each time.
pub(crate) struct Random(pub(crate) u64);

impl Random {
    pub(crate) fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }
}

#[test]
fn new_disks_are_in_order() {
    for blocks in [1024, 5000, 32768, 32768 + 100, 32768 + 5000, 4 * 32768] {
        assert_clean(&new(blocks), &format!("new-{blocks}"));
    }
}

#[test]
fn files_stay_after_a_restart() {
    let mut disk = new(8192);
    let (small, large) = (pattern(100, 1), pattern(9_000_000, 2));
    {
        let mut slots = slots();
        let mut fs = Ext2::open(&mut disk, 8192, &mut slots).unwrap();
        assert!(fs.was_clean());
        let users = fs.create(ROOT, b"users", true, 0).unwrap();
        let a = fs.create(users, b"small", false, 0).unwrap();
        write_all(&mut fs, a, 0, &small).unwrap();
        let b = fs.create(users, b"large", false, 0).unwrap();
        write_all(&mut fs, b, 0, &large).unwrap();
        fs.settle(5).unwrap();
    }
    assert_clean(&disk, "stay");
    let mut slots = slots();
    let mut fs = Ext2::open(&mut disk, 8192, &mut slots).unwrap();
    assert!(fs.was_clean());
    let users = find(&mut fs, ROOT, b"users").unwrap();
    let a = find(&mut fs, users, b"small").unwrap();
    let b = find(&mut fs, users, b"large").unwrap();
    assert!(read_all(&mut fs, a) == small && read_all(&mut fs, b) == large);
    assert_eq!(find(&mut fs, users, b"other"), None);
}

#[test]
fn modes_stay_and_change_nothing_else() {
    let mut disk = new(2048);
    let (file, directory);
    {
        let mut slots = slots();
        let mut fs = Ext2::open(&mut disk, 2048, &mut slots).unwrap();
        file = fs.create(ROOT, b"file", false, 1).unwrap();
        directory = fs.create(ROOT, b"directory", true, 1).unwrap();
        write_all(&mut fs, file, 0, b"contents").unwrap();
        assert_eq!(fs.inode(file).unwrap().permissions(), 0o644);
        assert_eq!(fs.inode(directory).unwrap().permissions(), 0o755);
        fs.set_mode(file, 0o000, 2).unwrap();
        write_all(&mut fs, file, 8, b" and more").unwrap();
        assert_eq!(fs.inode(file).unwrap().permissions(), 0);
        // Nothing gets another type, or runs as its owner on Linux.
        fs.set_mode(file, 0o177_777, 2).unwrap();
        fs.set_mode(directory, 0o6700, 2).unwrap();
        fs.settle(3).unwrap();
    }
    let mut slots = slots();
    let mut fs = Ext2::open(&mut disk, 2048, &mut slots).unwrap();
    let found = fs.inode(file).unwrap();
    assert_eq!((found.kind(), found.permissions()), (Type::File, 0o1777));
    assert_eq!(read_all(&mut fs, file), b"contents and more");
    let found = fs.inode(directory).unwrap();
    assert_eq!(
        (found.kind(), found.permissions()),
        (Type::Directory, 0o700)
    );
    drop(fs);
    assert_clean(&disk, "modes");
}

#[test]
fn old_contents_never_come_back() {
    let mut disk = new(4096);
    let mut slots = slots();
    let mut fs = Ext2::open(&mut disk, 4096, &mut slots).unwrap();
    let file = fs.create(ROOT, b"file", false, 0).unwrap();
    write_all(&mut fs, file, 0, &[7; 3 * BLOCK]).unwrap();
    fs.resize(file, 10, 0).unwrap();
    fs.resize(file, 5000, 0).unwrap();
    write_all(&mut fs, file, 20_000, &[8]).unwrap();
    let mut expected = vec![0; 20_001];
    expected[..10].fill(7);
    expected[20_000] = 8;
    assert!(read_all(&mut fs, file) == expected);
    fs.settle(0).unwrap();
    assert_clean(&disk, "old");
}

#[test]
fn a_full_disk_works_again_after_a_removal() {
    let mut disk = new(1024);
    let mut slots = slots();
    let mut fs = Ext2::open(&mut disk, 1024, &mut slots).unwrap();
    let before = fs.count_free().unwrap();
    for _ in 0..3 {
        let file = fs.create(ROOT, b"file", false, 0).unwrap();
        assert_eq!(
            write_all(&mut fs, file, 0, &vec![1; 1024 * BLOCK]),
            Err(Problem::Full)
        );
        assert_eq!(fs.count_free().unwrap().0, 0);
        assert_eq!(fs.create(ROOT, b"directory", true, 0), Err(Problem::Full));
        assert_eq!(fs.remove(ROOT, b"file", 0), Ok(file));
        // Someone could still read it.
        assert_eq!(fs.count_free().unwrap().0, 0);
        fs.free(file, 0).unwrap();
        assert_eq!(fs.count_free().unwrap(), before);
    }
    fs.settle(0).unwrap();
    assert_clean(&disk, "full");
}

#[test]
fn refuses_what_it_does_not_know() {
    let open = |disk: &mut Fake| {
        let mut slots = slots();
        Ext2::open(disk, 1024, &mut slots).map(|_| ())
    };
    let good = new(1024);
    assert_eq!(open(&mut good.clone()), Ok(()));
    let mut bad = good.clone();
    bad.data.fill(0);
    assert_eq!(open(&mut bad), Err(Problem::Unsupported));
    // Extents, as in ext4.
    let mut bad = good.clone();
    bad.data[SUPER + 96] |= 0x40;
    assert_eq!(open(&mut bad), Err(Problem::Unsupported));
    // Larger than the disk.
    let mut bad = good;
    bad.data[SUPER + 6] = 1;
    assert_eq!(open(&mut bad), Err(Problem::Damaged));
}

#[test]
fn nonsense_on_the_disk_is_no_crash() {
    let mut random = Random(99);
    let mut disk = new(1024);
    {
        let mut slots = slots();
        change_things(&mut disk, &mut slots, &mut random, 60).unwrap();
    }
    for _ in 0..400 {
        let mut bad = disk.clone();
        // Mostly where the interesting blocks are.
        for _ in 0..20 {
            let at = random.below(560 * BLOCK);
            let at = if random.below(2) == 0 {
                at % (12 * BLOCK)
            } else {
                at
            };
            bad.data[at] = random.below(256) as u8;
        }
        for _ in 0..5 {
            let at = 516 * BLOCK + random.below(40 * BLOCK);
            bad.data[at] = random.below(256) as u8;
        }
        let mut slots = slots();
        let _ = change_things(&mut bad, &mut slots, &mut random, 30);
    }
}

pub(crate) type Files = BTreeMap<Vec<u8>, Option<Vec<u8>>>;

/// Does random things in two directories, and keeps track of what should be there.
pub(crate) fn change_things(
    disk: &mut Fake,
    slots: &mut [Slot],
    random: &mut Random,
    count: usize,
) -> Result<[Files; 2]> {
    let mut fs = Ext2::open(disk, 1 << 20, slots)?;
    let second = match try_find(&mut fs, ROOT, b"second")? {
        Some(second) => second,
        None => fs.create(ROOT, b"second", true, 0)?,
    };
    let places = [ROOT, second];
    let mut files = [Files::new(), Files::new()];
    for step in 0..count {
        let side = random.below(2);
        let name = |random: &mut Random| {
            let number = random.below(40);
            format!("{number}{}", "x".repeat(number * 6)).into_bytes()
        };
        let old = name(random);
        let there = files[side].contains_key(&old);
        let inode = match try_find(&mut fs, places[side], &old)? {
            Some(inode) if there => inode,
            None if !there => {
                let is_directory = random.below(4) == 0;
                fs.create(places[side], &old, is_directory, 0)?;
                files[side].insert(old, (!is_directory).then(Vec::new));
                continue;
            }
            _ => return Err(Problem::Damaged),
        };
        match (random.below(5), files[side].get_mut(&old).unwrap()) {
            (0, _) => {
                fs.remove(places[side], &old, 0)?;
                fs.free(inode, 0)?;
                files[side].remove(&old);
            }
            (1, contents) => {
                let to = random.below(2);
                let new = name(random);
                let is_file = contents.is_some();
                if files[to].get(&new).is_some_and(|c| c.is_some() != is_file)
                    || (side, &old) == (to, &new)
                {
                    continue;
                }
                if let Some(replaced) = fs.rename((places[side], &old), (places[to], &new), 0)? {
                    fs.free(replaced, 0)?;
                }
                let moved = files[side].remove(&old).unwrap();
                files[to].insert(new, moved);
            }
            (2, Some(contents)) => {
                let size = random.below(contents.len() * 2 + 10);
                fs.resize(inode, size as u64, 0)?;
                contents.resize(size, 0);
            }
            (_, Some(contents)) => {
                let offset = random.below(contents.len() + 9000);
                let length = random.below(30_000);
                let data = pattern(length, step);
                write_all(&mut fs, inode, offset as u64, &data)?;
                if length > 0 {
                    contents.resize(contents.len().max(offset + length), 0);
                    contents[offset..offset + length].copy_from_slice(&data);
                }
            }
            _ => {}
        }
    }
    fs.settle(0)?;
    Ok(files)
}

pub(crate) fn assert_has(disk: &mut Fake, expected: &[Files; 2]) {
    let mut slots = slots();
    let mut fs = Ext2::open(disk, 1 << 20, &mut slots).unwrap();
    let second = find(&mut fs, ROOT, b"second").unwrap();
    for (directory, files) in [ROOT, second].into_iter().zip(expected) {
        let (mut place, mut name, mut count) = (0, [0; 255], 0);
        while let Some((inode, length)) = fs.next_entry(directory, &mut place, &mut name).unwrap() {
            let name = &name[..length];
            if directory == ROOT && [&b"second"[..], b"lost+found"].contains(&name) {
                continue;
            }
            count += 1;
            match &files[name] {
                Some(contents) => assert!(read_all(&mut fs, inode) == *contents),
                None => assert_eq!(fs.inode(inode).unwrap().kind(), Type::Directory),
            }
        }
        assert_eq!(count, files.len());
    }
}

#[test]
fn many_random_changes() {
    for seed in 1..=6 {
        let mut disk = new(8192);
        let mut slots = slots();
        let files = change_things(&mut disk, &mut slots, &mut Random(seed), 1500).unwrap();
        assert_has(&mut disk, &files);
        assert_clean(&disk, &format!("random-{seed}"));
    }
}

/// Stops the disk after every possible number of writes. What is there must still
/// work, and `e2fsck` must be able to repair it.
#[test]
fn stopping_at_any_moment_breaks_no_files() {
    let kept = pattern(200_000, 5);
    let mut start = new(1024);
    {
        let mut slots = slots();
        let mut fs = Ext2::open(&mut start, 1024, &mut slots).unwrap();
        let file = fs.create(ROOT, b"kept", false, 0).unwrap();
        write_all(&mut fs, file, 0, &kept).unwrap();
        for name in [&b"from"[..], b"to"] {
            fs.create(ROOT, name, true, 0).unwrap();
        }
        fs.settle(0).unwrap();
    }
    start.writes = 0;
    let steps = |disk: &mut Fake| -> Result<()> {
        let mut slots = slots();
        let mut fs = Ext2::open(disk, 1024, &mut slots)?;
        let from = find(&mut fs, ROOT, b"from").unwrap();
        let to = find(&mut fs, ROOT, b"to").unwrap();
        for name in [&b"a"[..], b"b"] {
            let file = fs.create(from, name, false, 0)?;
            write_all(&mut fs, file, 0, &pattern(70_000, 3))?;
        }
        let inner = fs.create(from, b"inner", true, 0)?;
        // Needs a second block.
        for i in 0..20 {
            fs.create(inner, format!("{i:0>240}").as_bytes(), false, 0)?;
        }
        fs.rename((from, b"inner"), (to, b"moved"), 0)?;
        if let Some(old) = fs.rename((from, b"a"), (from, b"b"), 0)? {
            fs.free(old, 0)?;
        }
        let b = fs.remove(from, b"b", 0)?;
        fs.resize(b, 60_000, 0)?;
        fs.free(b, 0)?;
        fs.settle(0)
    };
    let mut whole = start.clone();
    steps(&mut whole).unwrap();
    assert_clean(&whole, "whole");
    assert!(whole.writes > 100);
    let mut finished = 0;
    for limit in 0..whole.writes {
        let mut disk = start.clone();
        disk.limit = limit;
        assert_eq!(steps(&mut disk), Err(Problem::Broken));
        disk.limit = usize::MAX;
        if limit > 0
            && let Some((code, text)) = e2fsck(&disk, &format!("stop-{limit}"), &["-fy"])
        {
            // 1 means that it repaired something.
            assert!(code <= 1, "after {limit} writes: {code}\n{text}");
        }
        let mut slots = slots();
        let mut fs = Ext2::open(&mut disk, 1024, &mut slots).unwrap();
        let file = find(&mut fs, ROOT, b"kept").unwrap();
        assert!(read_all(&mut fs, file) == kept);
        // What moved can have both names. Then the rest of that can still happen.
        let [from, to] = [&b"from"[..], b"to"].map(|name| find(&mut fs, ROOT, name).unwrap());
        let inner = [(from, &b"inner"[..]), (to, b"moved")];
        if let [Some(first), Some(second)] = inner.map(|(at, name)| find(&mut fs, at, name)) {
            assert_eq!(first, second);
            assert_eq!(fs.rename(inner[0], inner[1], 0), Ok(None));
            assert_eq!(fs.rename(inner[1], inner[1], 0), Ok(None));
            assert_eq!(find(&mut fs, from, b"inner"), None);
            assert_eq!(find(&mut fs, to, b"moved"), Some(first));
            assert_eq!(fs.find(first, b".."), Ok(Some(to)));
            finished += 1;
        }
        // New files don't take blocks of old ones.
        let new = fs.create(ROOT, b"new", false, 0).unwrap();
        write_all(&mut fs, new, 0, &pattern(400_000, 9)).unwrap();
        assert!(read_all(&mut fs, file) == kept);
    }
    assert!(finished > 0);
}

/// Uses a disk that Linux made, with 1.5 GiB to have several groups.
#[test]
fn works_with_disks_from_linux() {
    let path = std::env::temp_dir().join(format!("minux-ext2-{}-linux", std::process::id()));
    let source = path.with_extension("files");
    fs::create_dir_all(source.join("deep/er")).unwrap();
    let data = pattern(5_000_000, 4);
    fs::write(source.join("deep/er/file"), &data).unwrap();
    let made = Command::new("mke2fs")
        .args(["-q", "-t", "ext2", "-b", "4096", "-d"])
        .args([&source, &path])
        .arg("60000")
        .status();
    fs::remove_dir_all(&source).unwrap();
    if made.is_err() {
        return;
    }
    assert!(made.unwrap().success());
    let mut disk = Fake {
        data: fs::read(&path).unwrap(),
        writes: 0,
        limit: usize::MAX,
    };
    fs::remove_file(&path).unwrap();
    let mut slots = Box::new([Slot::EMPTY; 96]);
    let mut fs = Ext2::open(&mut disk, 60000, &mut slots[..]).unwrap();
    let deep = find(&mut fs, ROOT, b"deep").unwrap();
    let deeper = find(&mut fs, deep, b"er").unwrap();
    let file = find(&mut fs, deeper, b"file").unwrap();
    assert!(read_all(&mut fs, file) == data);
    write_all(&mut fs, file, 4_999_000, &data).unwrap();
    fs.rename((deeper, b"file"), (ROOT, b"up"), 0).unwrap();
    fs.settle(0).unwrap();
    assert_clean(&disk, "linux");
}
