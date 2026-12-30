use super::*;
use files_core::{
    content::{Memory, PAGE},
    server::{Client, Server},
    tree::Node,
};
use files_protocol::{Failure as Why, flags};
use std::{boxed::Box, cell::RefCell, format, process::Command, rc::Rc, string::String};

/// Large enough for a home and the disk's own journal.
const SYSTEM: u32 = 8192;

/// The size of homes from older versions of Minux, and of most here.
const SMALL: u32 = 65536;

/// The disk of the system. It keeps what it's told in its own memory until a flush. Without
/// power, any part of that can be lost.
#[derive(Clone, Default)]
struct System(Rc<RefCell<Lazy>>);

#[derive(Default)]
struct Lazy {
    data: Vec<u8>,
    waiting: Vec<(u32, Block)>,
    writes: usize,
    /// When the power goes out.
    limit: Option<usize>,
}

impl Disk for System {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        let disk = self.0.borrow();
        let waiting = disk.waiting.iter().rev().find(|(other, _)| *other == block);
        match waiting {
            Some((_, waiting)) => *data = *waiting,
            None => data.copy_from_slice(&disk.data[block as usize * BLOCK..][..BLOCK]),
        }
        Ok(())
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        let mut disk = self.0.borrow_mut();
        if disk.limit == Some(disk.writes) {
            return Err(Broken);
        }
        disk.writes += 1;
        disk.waiting.push((block, *data));
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Broken> {
        let mut disk = self.0.borrow_mut();
        if disk.limit == Some(disk.writes) {
            return Err(Broken);
        }
        let Lazy { data, waiting, .. } = &mut *disk;
        for (block, new) in waiting.drain(..) {
            data[block as usize * BLOCK..][..BLOCK].copy_from_slice(&new);
        }
        Ok(())
    }
}

impl System {
    fn new() -> Self {
        let system = Self::default();
        system.0.borrow_mut().data = vec![0; SYSTEM as usize * BLOCK];
        let label = Label {
            name: "minux",
            id: [7; 16],
            time: 1,
            inodes: ext2::INODES,
        };
        ext2::format(&mut system.clone(), SYSTEM, &label).unwrap();
        let mut slots = vec![Slot::EMPTY; 96];
        let mut files = Ext2::open(system.clone(), SYSTEM, &mut slots).unwrap();
        files.add_journal().unwrap();
        files.settle(0).unwrap();
        system
    }

    /// What is on the disk after the power went out.
    fn after_cut(&self, random: &mut Steps) -> Self {
        let disk = self.0.borrow();
        let mut data = disk.data.clone();
        let keep = random.below(4);
        for (block, new) in &disk.waiting {
            if random.below(3) < keep {
                data[*block as usize * BLOCK..][..BLOCK].copy_from_slice(new);
            }
        }
        Self::from(data)
    }

    fn from(data: Vec<u8>) -> Self {
        let system = Self::default();
        system.0.borrow_mut().data = data;
        system
    }
}

/// The same steps every time.
struct Steps(u64);

impl Steps {
    fn below(&mut self, end: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % end
    }
}

struct Heap(Vec<Box<[u8; PAGE]>>);

impl Memory for Heap {
    fn add(&mut self) -> bool {
        self.0.push(Box::new([0; PAGE]));
        true
    }

    fn page(&self, number: u32) -> &[u8; PAGE] {
        &self.0[number as usize - 1]
    }

    fn page_mut(&mut self, number: u32) -> &mut [u8; PAGE] {
        &mut self.0[number as usize - 1]
    }
}

/// The file service of the system, with the container open. That is how a home reaches it.
struct Shared {
    server: Server<'static, Heap, System>,
    open: u64,
}

impl Shared {
    fn new(system: &System) -> Self {
        let nodes = vec![Node::FREE; 64].leak();
        let clients = vec![Client::NEW; 1].leak();
        let mut server = Server::new(nodes, clients, Heap(Vec::new()), &[], 1);
        let slots = vec![Slot::EMPTY; 256].leak();
        let disk = Ext2::open(system.clone(), SYSTEM, slots).unwrap();
        server
            .mount(disk, |name, why| panic!("{name:?}: {why:?}"))
            .unwrap();
        server.make_path(PLACE.as_bytes(), 0).unwrap();
        let grant = server.grant(PLACE.as_bytes(), 3).unwrap();
        let place = server.adopt(0, grant).unwrap();
        let wanted = flags::READ | flags::WRITE | flags::CREATE;
        let open = server.open(0, place, b"me.luks", wanted, 0).unwrap();
        Self { server, open }
    }
}

impl Storage for Shared {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure> {
        for (i, part) in to.chunks_mut(65536).enumerate() {
            let (at, length) = (at + i as u64 * 65536, part.len());
            let copy = |at: usize, from: &[u8]| part[at..][..from.len()].copy_from_slice(from);
            let done = self.server.read(0, self.open, at, length, copy);
            if done != Ok(length) {
                return Err(Failure::Broken);
            }
        }
        Ok(())
    }

    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure> {
        for (i, part) in from.chunks(65536).enumerate() {
            let at = Some(at + i as u64 * 65536);
            let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&part[at..][..to.len()]);
            match self.server.write(0, self.open, at, part.len(), 0, copy) {
                Ok((done, _)) if done == part.len() => {}
                Ok(_) | Err(Why::NoSpace) => return Err(Failure::Full),
                Err(_) => return Err(Failure::Broken),
            }
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Failure> {
        self.server.save(0, self.open).map_err(|_| Failure::Broken)
    }
}

fn random(to: &mut [u8]) -> Result<(), Problem> {
    use std::io::Read;
    let mut file = std::fs::File::open("/dev/urandom").unwrap();
    file.read_exact(to).map_err(|_| Problem::NotRandom)
}

fn new_home() -> (System, Key) {
    let system = System::new();
    let mut shared = Shared::new(&system);
    shared
        .server
        .resize(0, shared.open, size(SMALL), 0)
        .unwrap();
    let key = create(
        &mut shared,
        SMALL,
        b"secret",
        Cost::NONE,
        None,
        1,
        &mut random,
    )
    .unwrap();
    shared.server.settle(0).unwrap();
    (system, key)
}

fn open_home(system: &System, key: &Key) -> Ext2<'static, Container<Shared>> {
    let disk = Container::open(Shared::new(system), size(SMALL), key).unwrap();
    let slots = vec![Slot::EMPTY; 256].leak();
    Ext2::open(disk, SMALL, slots).unwrap()
}

/// Has Linux's own tool look for mistakes, if this computer has it.
fn check(data: &[u8], name: &str, options: &str) {
    let path = std::env::temp_dir().join(format!("minux-home-{}-{name}", std::process::id()));
    std::fs::write(&path, data).unwrap();
    let run = Command::new("e2fsck").arg(options).arg(&path).output();
    std::fs::remove_file(&path).unwrap();
    if let Ok(run) = run {
        let text = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.code().unwrap() <= 1, "{name}: {text}");
    }
}

/// What Linux sees after `cryptsetup open`.
fn decrypted(system: &System, key: &Key, blocks: u32) -> Vec<u8> {
    let mut disk = Container::open(Shared::new(system), size(blocks), key).unwrap();
    let mut all = vec![0; blocks as usize * BLOCK];
    let (blocks, _) = all.as_chunks_mut::<BLOCK>();
    for (i, block) in (0..).zip(blocks) {
        disk.read(i, block).unwrap();
    }
    all
}

fn put(files: &mut Ext2<Container<Shared>>, name: &[u8], data: &[u8]) -> Result<(), ext2::Problem> {
    let inode = match files.find(ext2::ROOT, name)? {
        Some(inode) => inode,
        None => files.create(ext2::ROOT, name, false, 0)?,
    };
    files.resize(inode, 0, 0)?;
    for (i, part) in data.chunks(65536).enumerate() {
        let copy = |at: usize, to: &mut [u8]| to.copy_from_slice(&part[at..][..to.len()]);
        if files.write(inode, i as u64 * 65536, part.len(), 0, copy)? < part.len() {
            return Err(ext2::Problem::Full);
        }
    }
    Ok(())
}

fn get(files: &mut Ext2<Container<Shared>>, name: &[u8]) -> Option<Vec<u8>> {
    let inode = files.find(ext2::ROOT, name).unwrap()?;
    let mut data = vec![0; files.inode(inode).unwrap().size() as usize];
    let length = data.len();
    files
        .read(inode, 0, length, |at, from| {
            data[at..][..from.len()].copy_from_slice(from);
        })
        .unwrap();
    Some(data)
}

#[test]
fn the_disk_gives_nothing_away() {
    let (system, key) = new_home();
    let name = b"a very private name";
    let text = b"what nobody else may read";
    let mut files = open_home(&system, &key);
    put(&mut files, name, text).unwrap();
    files.settle(0).unwrap();
    drop(files);
    let has = |data: &[u8], text: &[u8]| data.windows(text.len()).any(|part| part == text);
    {
        let disk = system.0.borrow();
        assert!(!has(&disk.data, name) && !has(&disk.data, text));
        // Its own name is no secret.
        assert!(has(&disk.data, b"me.luks"));
        check(&disk.data, "system", "-fn");
    }
    let inside = decrypted(&system, &key, SMALL);
    assert!(has(&inside, name) && has(&inside, text));
    check(&inside, "inside", "-fn");
    let mut files = open_home(&system, &key);
    assert!(files.was_clean());
    assert_eq!(get(&mut files, name).unwrap(), text);
}

#[test]
fn it_takes_only_the_room_it_needs() {
    let (system, key) = new_home();
    let used = |system: &System| {
        let disk = system.0.borrow();
        disk.data
            .chunks(BLOCK)
            .filter(|b| b.iter().any(|b| *b != 0))
            .count()
    };
    let empty = used(&system);
    // Its tables, its journal and the one of the system take 4 MB each.
    assert!(empty < 13 * 256, "{empty}");
    let mut files = open_home(&system, &key);
    for i in 0..10 {
        // Again and again in the same place.
        put(&mut files, b"file", &vec![i; 1 << 20]).unwrap();
    }
    files.settle(0).unwrap();
    let more = used(&system) - empty;
    assert!((256..600).contains(&more), "{more}");
}

#[test]
fn a_full_disk_harms_nothing() {
    let (system, key) = new_home();
    let mut files = open_home(&system, &key);
    put(&mut files, b"first", &[1; 10_000]).unwrap();
    let mut count = 0;
    let why = loop {
        match put(&mut files, format!("{count}").as_bytes(), &vec![2; 1 << 20]) {
            Ok(()) => count += 1,
            Err(why) => break why,
        }
    };
    // The container promises 256 MB, but the disk has 32.
    assert_eq!(why, ext2::Problem::Full);
    assert!((5..30).contains(&count), "{count}");
    files.commit().unwrap();
    // What there is can still change, and room comes back.
    put(&mut files, b"first", &[3; 10_000]).unwrap();
    let old = files.remove(ext2::ROOT, b"0", 0).unwrap();
    files.free(old, 0).unwrap();
    files.commit().unwrap();
    put(&mut files, b"another", &[4; 900_000]).unwrap();
    files.settle(0).unwrap();
    drop(files);
    check(&decrypted(&system, &key, SMALL), "full", "-fn");
    let mut files = open_home(&system, &key);
    assert_eq!(get(&mut files, b"first").unwrap(), [3; 10_000]);
    assert_eq!(get(&mut files, b"another").unwrap(), [4; 900_000]);
    for i in 1..count {
        let data = get(&mut files, format!("{i}").as_bytes()).unwrap();
        assert!(data.len() == 1 << 20 && data.iter().all(|b| *b == 2));
    }
}

/// Each file says in every byte which step wrote it. After a cut, a file is as it was after
/// some step, not older than the last commit.
#[test]
fn a_power_cut_harms_no_home() {
    let (system, key) = new_home();
    let clean = system.0.borrow().data.clone();
    std::thread::scope(|scope| {
        for first in 0..4 {
            let (clean, key) = (&clean, &key);
            scope.spawn(move || cut_power(clean, key, (first..60).step_by(4)));
        }
    });
}

fn cut_power(clean: &[u8], key: &Key, seeds: impl Iterator<Item = u64>) {
    const FILES: u64 = 5;
    for seed in seeds {
        let mut steps = Steps((seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15));
        let system = System::from(clean.to_vec());
        let mut files = open_home(&system, key);
        let start = system.0.borrow().writes;
        system.0.borrow_mut().limit = Some(start + steps.below(3000) as usize);
        // For each file: the versions it may have, by their step and length.
        let mut maybe = vec![vec![None]; FILES as usize];
        for step in 1..=250u64 {
            let i = steps.below(FILES) as usize;
            let name = [b'a' + i as u8];
            let length = steps.below(300_000) as usize;
            let new = format!("new-{step}");
            // Like programs that save safely: a new file takes the place of the old one.
            let mut save = || {
                put(&mut files, new.as_bytes(), &vec![step as u8; length])?;
                files.commit()?;
                let old = files.rename((ext2::ROOT, new.as_bytes()), (ext2::ROOT, &name), 0)?;
                old.map_or(Ok(()), |old| files.free(old, 0))
            };
            let saved = save();
            // Even if this failed, some of it may be there.
            maybe[i].push(Some((step as u8, length)));
            if saved.is_err() {
                break;
            }
            if steps.below(4) == 0 {
                if files.commit().is_err() {
                    break;
                }
                for all in &mut maybe {
                    all.drain(..all.len() - 1);
                }
            }
        }
        drop(files);
        let after = system.after_cut(&mut steps);
        // The system repairs itself first, and then the home.
        drop(open_home(&after, key));
        if seed % 5 == 0 {
            check(
                &decrypted(&after, key, SMALL),
                &format!("cut-{seed}"),
                "-fp",
            );
        }
        let mut files = open_home(&after, key);
        for (i, maybe) in maybe.iter().enumerate() {
            let found = get(&mut files, &[b'a' + i as u8]);
            let fits = maybe.iter().any(|version| match (version, &found) {
                (None, None) => true,
                (Some((step, length)), Some(data)) => {
                    data.len() == *length && data.iter().all(|byte| byte == step)
                }
                _ => false,
            });
            assert!(fits, "seed {seed}, file {i}: {:?}", found.map(|d| d.len()));
        }
    }
}

#[test]
fn an_old_home_gets_more_room() {
    const LARGE: u32 = SMALL + 2 * STEP;
    let (system, key) = new_home();
    let mut files = open_home(&system, &key);
    put(&mut files, b"old", &[5; 100_000]).unwrap();
    files.settle(0).unwrap();
    drop(files);
    let open = || {
        let mut shared = Shared::new(&system);
        let file = shared.open;
        shared.server.resize(0, file, size(LARGE), 0).unwrap();
        let disk = Container::open(shared, size(LARGE), &key).unwrap();
        Ext2::open(disk, LARGE, vec![Slot::EMPTY; 256].leak()).unwrap()
    };
    // The first login has no time for all of it.
    let mut steps = 0..1;
    let mut files = open();
    assert_eq!(
        grow(&mut files, LARGE, || steps.next().is_some()),
        Ok(false)
    );
    assert_eq!(files.blocks(), SMALL + STEP);
    drop(files);
    let mut files = open();
    assert_eq!(files.blocks(), SMALL + STEP);
    assert_eq!(grow(&mut files, LARGE, || true), Ok(true));
    assert_eq!(files.blocks(), LARGE);
    put(&mut files, b"new", &[6; 5_000_000]).unwrap();
    files.settle(0).unwrap();
    drop(files);
    let mut files = open();
    assert_eq!(get(&mut files, b"old").unwrap(), [5; 100_000]);
    assert_eq!(get(&mut files, b"new").unwrap(), [6; 5_000_000]);
    drop(files);
    check(&system.0.borrow().data, "grown-system", "-fn");
    check(&decrypted(&system, &key, LARGE), "grown", "-fn");
}

/// How a home that wasn't encrypted moves into a container whose password is there already.
#[test]
fn files_move_into_a_new_home() {
    let mut header = Fake(vec![0; CONTENTS as usize]);
    let random = &mut random;
    let key = create_header(&mut header, b"secret", Cost::NONE, None, random).unwrap();
    let mut home = Fake(vec![0; size(SMALL) as usize]);
    copy_header(&mut header, &mut home).unwrap();
    format(&mut home, SMALL, &key, 5, random).unwrap();
    let key = unlock(&mut home, b"secret", None).unwrap();

    let mut data = vec![0; 200_000];
    for (i, byte) in data.iter_mut().enumerate() {
        *byte = (i / 7) as u8;
    }
    let mut slots = Filling::<Fake>::slots().unwrap();
    let disk = Container::open(&mut home, size(SMALL), &key).unwrap();
    let mut files = Filling::new(disk, &mut slots, 9).unwrap();
    let mut directory = Filling::<Fake>::TOP;
    for i in 0..50 {
        let name = format!("directory {i}");
        directory = files.add(directory, name.as_bytes(), true, 0o700).unwrap();
        let file = files.add(directory, b"file", false, 0o755).unwrap();
        for (i, part) in data.chunks(WRITES_AT_ONCE).enumerate() {
            let at = (i * WRITES_AT_ONCE) as u64;
            files.write(file, at, part).unwrap();
        }
        files.resize(file, 1 << 32).unwrap();
    }
    files.save().unwrap();

    let mut slots = Filling::<Fake>::slots().unwrap();
    let disk = Container::open(&mut home, size(SMALL), &key).unwrap();
    let mut files = Filling::new(disk, &mut slots, 9).unwrap();
    let mut directory = Filling::<Fake>::TOP;
    for i in 0..50 {
        let name = format!("directory {i}");
        directory = files.find(directory, name.as_bytes()).unwrap();
        let file = files.find(directory, b"file").unwrap();
        assert_eq!(files.size(file), Ok(1 << 32));
        assert_eq!(files.is(file, 100, &data[100..]), Ok(true));
        assert_eq!(files.is(file, 101, &data[100..]), Ok(false));
        assert_eq!(files.is(file, 1 << 31, &[0; 9]), Ok(true));
    }
    assert_eq!(files.find(directory, b"other"), Err(Problem::Damaged));
}

struct Fake(Vec<u8>);

impl Storage for &mut Fake {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure> {
        (**self).read(at, to)
    }

    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure> {
        (**self).write(at, from)
    }

    fn flush(&mut self) -> Result<(), Failure> {
        Ok(())
    }
}

impl Storage for Fake {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure> {
        to.copy_from_slice(&self.0[at as usize..][..to.len()]);
        Ok(())
    }

    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure> {
        self.0[at as usize..][..from.len()].copy_from_slice(from);
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Failure> {
        Ok(())
    }
}
