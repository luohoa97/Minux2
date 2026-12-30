use super::{tests::*, *};
use std::{format, process::Command, string::String, vec, vec::Vec};

/// A disk that keeps what it's told in its own memory for a while. Without power, any
/// part of that can be lost, in any order.
#[derive(Clone)]
struct Lazy {
    disk: Fake,
    /// What a flush would write.
    waiting: Vec<(u32, Block)>,
}

impl Lazy {
    fn new(disk: Fake) -> Self {
        Self {
            disk,
            waiting: Vec::new(),
        }
    }

    /// What is left after a power cut.
    fn cut(&self, random: &mut Random) -> Fake {
        let mut disk = self.disk.clone();
        disk.limit = usize::MAX;
        let keep = random.below(4);
        for (block, data) in &self.waiting {
            if random.below(3) < keep {
                (&mut disk).write(*block, data).unwrap();
            }
        }
        disk
    }
}

impl Disk for &mut Lazy {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        match self.waiting.iter().rev().find(|(other, _)| *other == block) {
            Some((_, waiting)) => *data = *waiting,
            None => (&mut self.disk).read(block, data)?,
        }
        Ok(())
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        if self.disk.writes == self.disk.limit {
            return Err(Broken);
        }
        self.disk.writes += 1;
        self.waiting.push((block, *data));
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Broken> {
        for (block, data) in self.waiting.drain(..) {
            let at = block as usize * BLOCK;
            self.disk.data[at..][..BLOCK].copy_from_slice(&data);
        }
        Ok(())
    }
}

const SIZE: u32 = 8192;
/// Many copies of this are quicker.
const SMALL: u32 = 4096;

fn with_journal(size: u32) -> Fake {
    let mut disk = new(size);
    let mut slots = slots();
    let mut fs = Ext2::open(&mut disk, size, &mut slots).unwrap();
    fs.add_journal().unwrap();
    assert!(fs.has_journal());
    disk
}

fn is_marked(disk: &Fake) -> bool {
    get32(&disk.data[SUPER..], 96) & NEEDS_JOURNAL != 0
}

/// Linux's tool finds nothing wrong, after it did what the journal says.
fn assert_consistent(disk: &Fake, name: &str) {
    let Some((code, text)) = e2fsck(disk, name, &["-fp"]) else {
        return;
    };
    assert_eq!(code & !1, 0, "{name}: {text}");
    // Those are normal after a restart, and nothing else may be there.
    for line in text.lines() {
        let expected = [
            "recovering journal",
            " files (",
            "Clearing orphaned",
            "FILE SYSTEM",
        ];
        assert!(expected.iter().any(|e| line.contains(e)), "{name}: {text}");
    }
}

#[test]
fn linux_likes_the_journal() {
    let disk = with_journal(SIZE);
    assert_clean(&disk, "journal-new");
    if let Some((_, text)) = e2fsck(&disk, "journal-verbose", &["-fnv"]) {
        assert!(!text.contains("rror"), "{text}");
    }
    let mut disk = disk;
    let mut slots = slots();
    let files = change_things(&mut disk, &mut slots, &mut Random(3), 400).unwrap();
    assert!(!is_marked(&disk));
    assert_clean(&disk, "journal-used");
    assert_has(&mut disk, &files);
}

#[test]
fn many_random_changes_with_a_journal() {
    for (seed, room) in (1..=6).zip([96, 96, 150, 150, 256, 256]) {
        let mut disk = with_journal(SIZE);
        let mut slots = vec![Slot::EMPTY; room];
        let files = change_things(&mut disk, &mut slots, &mut Random(seed), 1500).unwrap();
        assert_has(&mut disk, &files);
        assert_clean(&disk, &format!("journal-random-{seed}"));
    }
}

#[test]
fn removes_what_was_just_written() {
    let mut disk = with_journal(SIZE);
    // As many as the file service has. Most of them have data that isn't on the disk yet.
    let mut slots = vec![Slot::EMPTY; 256];
    let mut fs = Ext2::open(&mut disk, SIZE, &mut slots).unwrap();
    let before = fs.count_free().unwrap();
    for blocks in (16..1024).step_by(48) {
        let file = fs.create(ROOT, b"file", false, 0).unwrap();
        write_all(&mut fs, file, 0, &pattern(blocks * BLOCK, blocks)).unwrap();
        assert_eq!(fs.remove(ROOT, b"file", 0), Ok(file));
        assert_eq!(fs.free(file, 0), Ok(()), "{blocks} blocks");
        assert_eq!(fs.count_free().unwrap(), before);
    }
    fs.settle(0).unwrap();
    assert_clean(&disk, "journal-just-written");
}

/// Names, and what is in those that are files.
type Contents = Vec<(Vec<u8>, Vec<u8>)>;

/// Changes things, and remembers how everything was after each step.
#[derive(Default)]
struct Story {
    states: Vec<Contents>,
    /// Which one must survive.
    safe: usize,
}

fn contents(fs: &mut Ext2<impl Disk>) -> Contents {
    let mut all = Vec::new();
    let mut names = Vec::new();
    for (directory, prefix) in [(ROOT, 0), (find(fs, ROOT, b"in").unwrap(), 1)] {
        let (mut place, mut name) = (0, [0; 255]);
        while let Some((inode, length)) = fs.next_entry(directory, &mut place, &mut name).unwrap() {
            let mut full = vec![prefix];
            full.extend(&name[..length]);
            names.push((full, inode));
        }
    }
    names.sort();
    for (name, inode) in names {
        let data = match fs.inode(inode).unwrap().kind() {
            Type::File => read_all(fs, inode),
            _ => Vec::new(),
        };
        all.push((name, data));
    }
    all
}

impl Story {
    fn note(&mut self, fs: &mut Ext2<impl Disk>) {
        self.states.push(contents(fs));
    }

    fn commit(&mut self, fs: &mut Ext2<impl Disk>) -> Result<()> {
        fs.commit()?;
        self.safe = self.states.len() - 1;
        Ok(())
    }

    fn run(&mut self, disk: &mut Lazy, room: usize, seed: u64) -> Result<()> {
        let mut slots = vec![Slot::EMPTY; room];
        let mut random = Random(seed);
        let mut fs = Ext2::open(disk, SMALL, &mut slots)?;
        self.note(&mut fs);
        let inner = find(&mut fs, ROOT, b"in").unwrap();
        let mut names = Vec::<(u32, Vec<u8>)>::new();
        for step in 0..60 {
            let place = [ROOT, inner][random.below(2)];
            let i = random.below(names.len().max(1));
            match random.below(6) {
                0 | 1 if !names.is_empty() => {
                    let (from, name) = names.swap_remove(i);
                    let inode = fs.remove(from, &name, 0)?;
                    self.note(&mut fs);
                    if random.below(2) == 0 {
                        // Someone still has it open.
                        self.commit(&mut fs)?;
                    }
                    if random.below(4) > 0 {
                        fs.free(inode, 0)?;
                    }
                }
                2 if !names.is_empty() => {
                    let (from, name) = names.swap_remove(i);
                    let new = format!("moved {step}").into_bytes();
                    fs.rename((from, &name), (place, &new), 0)?;
                    names.push((place, new));
                }
                _ => {
                    let name = format!("{step}{}", "y".repeat(random.below(200))).into_bytes();
                    let file = fs.create(place, &name, false, 0)?;
                    self.note(&mut fs);
                    names.push((place, name));
                    let mut data = pattern(random.below(65_000), step);
                    if step % 5 == 0 && data.len() > 4 {
                        // Like a block of the journal.
                        data[..4].copy_from_slice(&[0xc0, 0x3b, 0x39, 0x98]);
                    }
                    write_all(&mut fs, file, 0, &data)?;
                }
            }
            self.note(&mut fs);
            match random.below(20) {
                0 => {
                    fs.settle(0)?;
                    self.safe = self.states.len() - 1;
                }
                1..4 => self.commit(&mut fs)?,
                _ => {}
            }
        }
        Ok(())
    }
}

fn start_of_story() -> Fake {
    let mut disk = with_journal(SMALL);
    {
        let mut slots = slots();
        let mut fs = Ext2::open(&mut disk, SMALL, &mut slots).unwrap();
        fs.create(ROOT, b"in", true, 0).unwrap();
        for i in 0..3 {
            let file = fs.create(ROOT, format!("old {i}").as_bytes(), false, 0);
            write_all(&mut fs, file.unwrap(), 0, &pattern(100_000, i)).unwrap();
        }
        fs.settle(0).unwrap();
    }
    disk.writes = 0;
    disk
}

/// Cuts the power at many writes, and loses some of what the disk hadn't stored yet.
#[test]
fn a_power_cut_at_any_moment() {
    let start = start_of_story();
    for (seed, room) in [(1, 96), (2, 256), (3, 256)] {
        let mut whole = Lazy::new(start.clone());
        Story::default().run(&mut whole, room, seed).unwrap();
        let writes = whole.disk.writes;
        assert!(writes > 300, "{writes}");
        let mut random = Random(seed + 100);
        let mut marked = 0;
        for limit in (seed as usize - 1..writes).step_by(3) {
            let mut disk = Lazy::new(start.clone());
            disk.disk.limit = limit;
            let mut story = Story::default();
            assert_eq!(story.run(&mut disk, room, seed), Err(Problem::Broken));
            let mut after = disk.cut(&mut random);
            let name = format!("cut-{seed}-{limit}");
            marked += usize::from(is_marked(&after));
            if limit % 4 == 0 {
                assert_consistent(&after, &name);
            }
            // Minux does the same by itself.
            let mut slots = slots();
            let mut fs = Ext2::open(&mut after, SMALL, &mut slots).unwrap();
            let there = contents(&mut fs);
            assert!(story.states[story.safe..].contains(&there), "{name}");
            fs.settle(0).unwrap();
            if limit % 4 == 1 {
                assert_clean(&after, &name);
            }
        }
        assert!(marked > writes / 6);
    }
}

/// The disk fails now and then, and works again later.
#[test]
fn trying_again_after_the_disk_failed() {
    let mut start = start_of_story();
    let mut whole = start.clone();
    let steps = |disk: &mut Fake, patient: bool| {
        let mut slots = slots();
        let mut fs = Ext2::open(disk, SMALL, &mut slots).unwrap();
        for i in 0..8 {
            let name = format!("new {i}");
            let mut again = |f: &mut dyn FnMut(&mut Ext2<&mut Fake>) -> Result<()>| {
                while let Err(problem) = f(&mut fs) {
                    assert!(patient && problem == Problem::Broken);
                    fs.cache.disk.limit = usize::MAX;
                }
            };
            again(&mut |fs| fs.create(ROOT, name.as_bytes(), false, 0).map(|_| ()));
            again(&mut |fs| {
                let file = fs.find(ROOT, name.as_bytes())?.unwrap();
                write_all(fs, file, 0, &pattern(30_000, i))
            });
            if i % 2 == 1 {
                again(&mut |fs| fs.commit());
            }
        }
        while fs.settle(0).is_err() {
            assert!(patient);
            fs.cache.disk.limit = usize::MAX;
        }
        contents(&mut fs)
    };
    let expected = steps(&mut whole, false);
    start.writes = 0;
    for limit in 0..whole.writes {
        let mut disk = start.clone();
        disk.limit = limit;
        assert!(steps(&mut disk, true) == expected, "after {limit}");
        if limit % 4 == 0 {
            assert_clean(&disk, &format!("again-{limit}"));
        }
    }
}

/// Stops while it adds the journal, and tries again.
#[test]
fn adding_a_journal_can_stop() {
    let mut start = new(SMALL);
    let files = change_things(&mut start, &mut slots(), &mut Random(5), 200).unwrap();
    start.writes = 0;
    let add = |disk: &mut Lazy| {
        let mut slots = slots();
        Ext2::open(disk, SMALL, &mut slots)?.add_journal()
    };
    let mut whole = Lazy::new(start.clone());
    add(&mut whole).unwrap();
    let mut random = Random(9);
    for limit in
        (0..whole.disk.writes).filter(|limit| limit % 9 == 0 || limit + 30 > whole.disk.writes)
    {
        let mut disk = Lazy::new(start.clone());
        disk.disk.limit = limit;
        assert_eq!(add(&mut disk), Err(Problem::Broken));
        // Everything reached the disk, or only a part.
        let mut after = disk.cut(&mut random);
        if limit % 2 == 0 {
            (&mut disk).flush().unwrap();
            after = disk.disk;
            after.limit = usize::MAX;
        }
        assert_has(&mut after, &files);
        let mut slots = slots();
        let mut fs = Ext2::open(&mut after, SMALL, &mut slots).unwrap();
        if !fs.has_journal() {
            fs.add_journal().unwrap();
        }
        fs.settle(0).unwrap();
        assert_has(&mut after, &files);
        assert_consistent(&after, &format!("add-{limit}"));
    }
}

/// Repeats a journal that Linux's own tool wrote, and compares with what that tool
/// makes of it.
#[test]
fn repeats_a_journal_from_linux() {
    let path = std::env::temp_dir().join(format!("minux-ext2-{}-debugfs", std::process::id()));
    let run = |program: &str, arguments: &[&str]| {
        let run = Command::new(program).args(arguments).arg(&path).output();
        run.ok().inspect(|run| {
            let text = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.code().unwrap() <= 1, "{program}: {text}");
        })
    };
    std::fs::write(&path, vec![0; SMALL as usize * BLOCK]).unwrap();
    let from = path.with_extension("blocks");
    let mut blocks = pattern(4 * BLOCK, 7);
    // Has to be escaped.
    blocks[BLOCK..][..4].copy_from_slice(&[0xc0, 0x3b, 0x39, 0x98]);
    std::fs::write(&from, &blocks).unwrap();
    let from = from.to_str().unwrap();
    let commands = format!(
        "jo\njw -b 3000,3001,3002,3003 {from}\njw -r 3002\njw -b 3003,3000 {from}\n\
         jw -b 3005 -c {from}\njc\n"
    );
    let script = path.with_extension("commands");
    std::fs::write(&script, commands).unwrap();
    let there = run("mke2fs", &["-q", "-t", "ext3", "-b", "4096"]).is_some()
        && run("debugfs", &["-w", "-f", script.to_str().unwrap()]).is_some();
    let read = || Fake {
        data: std::fs::read(&path).unwrap(),
        writes: 0,
        limit: usize::MAX,
    };
    let mut ours = read();
    let theirs = there
        .then(|| run("e2fsck", &["-fy"]))
        .flatten()
        .map(|_| read());
    for file in [&path, &script, &path.with_extension("blocks")] {
        std::fs::remove_file(file).unwrap();
    }
    let Some(theirs) = theirs else {
        return;
    };
    assert!(is_marked(&ours));
    let mut slots = slots();
    let mut fs = Ext2::open(&mut ours, SMALL, &mut slots).unwrap();
    assert!(fs.has_journal());
    fs.create(ROOT, b"new", false, 0).unwrap();
    fs.settle(0).unwrap();
    let place = |disk: &Fake, block: usize| disk.data[block * BLOCK..][..BLOCK].to_vec();
    for block in 3000..3006 {
        assert!(place(&ours, block) == place(&theirs, block), "{block}");
    }
    assert!(place(&ours, 3000) == blocks[BLOCK..2 * BLOCK]);
    assert!(place(&ours, 3001) == blocks[BLOCK..2 * BLOCK]);
    assert!(place(&ours, 3002) == vec![0; BLOCK]);
    assert!(place(&ours, 3005) == vec![0; BLOCK]);
    assert_clean(&ours, "debugfs");
}

#[test]
fn a_disk_grows_or_stays_as_it_was() {
    const OLD: u32 = 2 * BITS;
    const NEW: u32 = 4 * BITS;
    let mut start = with_journal(OLD);
    let data = pattern(5_000_000, 3);
    {
        let mut slots = slots();
        let mut fs = Ext2::open(&mut start, OLD, &mut slots).unwrap();
        let file = fs.create(ROOT, b"old", false, 0).unwrap();
        write_all(&mut fs, file, 0, &data).unwrap();
        // The computer stops here, so growing also has to finish what is in the journal.
        fs.commit().unwrap();
    }
    start.data.resize(NEW as usize * BLOCK, 0);
    let mut grown = false;
    for writes in 0.. {
        let mut disk = start.clone();
        disk.limit = disk.writes + writes;
        let mut slots = slots();
        let done = Ext2::open(&mut disk, NEW, &mut slots).and_then(|mut fs| fs.grow(NEW));
        disk.limit = usize::MAX;
        let mut fs = Ext2::open(&mut disk, NEW, &mut slots).unwrap();
        // It never goes back.
        assert!(fs.blocks() == NEW || fs.blocks() == OLD && !grown);
        grown = fs.blocks() == NEW;
        assert!(grown || done.is_err());
        let file = find(&mut fs, ROOT, b"old").unwrap();
        assert!(read_all(&mut fs, file) == data);
        // The next try goes on from there.
        fs.grow(NEW).unwrap();
        assert_eq!((fs.blocks(), fs.inodes()), (NEW, 4 * INODES));
        if done.is_ok() {
            // More than was there before.
            let file = fs.create(ROOT, b"new", false, 0).unwrap();
            let large = pattern(300 << 20, 5);
            write_all(&mut fs, file, 0, &large).unwrap();
            fs.settle(0).unwrap();
            assert!(read_all(&mut fs, file) == large);
            assert_clean(&disk, "grown");
            break;
        }
        fs.settle(0).unwrap();
        if writes % 8 == 0 {
            assert_clean(&disk, "grown-later");
        }
    }
    assert!(grown);
}
