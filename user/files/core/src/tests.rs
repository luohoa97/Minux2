use crate::{
    archive::Problem,
    content::{Content, MAX_SIZE, Memory, PAGE, Pages},
    mount::LeftOut,
    server::{Client, Grant, MAX_OPEN, Server, Status},
    tree::Node,
};
use abi::rights;
use ext2::{BLOCK, Block, Broken, Disk, Ext2, Label, ROOT, Slot};
use files_protocol::{
    Failure::{self, *},
    WITHOUT_PRIVATE, downloads, entry, flags, node,
};
use std::{
    boxed::Box,
    cell::{Cell, RefCell},
    format,
    rc::Rc,
    string::String,
    vec,
    vec::Vec,
};

const READ: u8 = rights::READ;
const WRITE: u8 = rights::WRITE;
const BOTH: u8 = READ | WRITE;
const R: u64 = flags::READ;
const RW: u64 = flags::READ | flags::WRITE;
const NEW: u64 = RW | flags::CREATE;

/// Pages, up to a limit.
struct Heap {
    pages: Vec<Box<[u8; PAGE]>>,
    limit: Rc<Cell<usize>>,
}

impl Memory for Heap {
    fn add(&mut self) -> bool {
        let fits = self.pages.len() < self.limit.get();
        if fits {
            // Not zeros, because nothing promises that.
            self.pages.push(Box::new([0xaa; PAGE]));
        }
        fits
    }

    fn page(&self, number: u32) -> &[u8; PAGE] {
        &self.pages[number as usize - 1]
    }

    fn page_mut(&mut self, number: u32) -> &mut [u8; PAGE] {
        &mut self.pages[number as usize - 1]
    }
}

fn heap(limit: usize) -> Heap {
    Heap {
        pages: Vec::new(),
        limit: Rc::new(Cell::new(limit)),
    }
}

/// A disk whose contents outlive the server.
#[derive(Clone)]
struct Fake {
    data: Rc<RefCell<Vec<u8>>>,
    works: Rc<Cell<bool>>,
    /// How many writes there are until the power goes out.
    left: Rc<Cell<usize>>,
}

impl Disk for Fake {
    fn read(&mut self, block: u32, data: &mut Block) -> Result<(), Broken> {
        data.copy_from_slice(&self.data.borrow()[block as usize * BLOCK..][..BLOCK]);
        self.works.get().then_some(()).ok_or(Broken)
    }

    fn write(&mut self, block: u32, data: &Block) -> Result<(), Broken> {
        if let Some(left) = self.left.get().checked_sub(1) {
            self.left.set(left);
            self.data.borrow_mut()[block as usize * BLOCK..][..BLOCK].copy_from_slice(data);
        }
        self.works.get().then_some(()).ok_or(Broken)
    }

    fn flush(&mut self) -> Result<(), Broken> {
        Ok(())
    }
}

const BLOCKS: u32 = 2048;

fn new_disk() -> Fake {
    new_disk_with(BLOCKS)
}

fn new_disk_with(blocks: u32) -> Fake {
    let mut disk = Fake {
        data: Rc::new(RefCell::new(vec![0; blocks as usize * BLOCK])),
        works: Rc::new(Cell::new(true)),
        left: Rc::new(Cell::new(usize::MAX)),
    };
    let label = Label {
        name: "test",
        id: [7; 16],
        time: 0,
        inodes: ext2::INODES,
    };
    ext2::format(&mut disk, blocks, &label).unwrap();
    disk
}

fn open(disk: &Fake) -> Ext2<'static, Fake> {
    let blocks = (disk.data.borrow().len() / BLOCK) as u32;
    Ext2::open(disk.clone(), blocks, vec![Slot::EMPTY; 96].leak()).unwrap()
}

/// Client 0 has all of `/var` open as 0, and `/etc` as 1.
type TestServer = Server<'static, Heap, Fake>;

fn server_with(image: Vec<u8>, nodes: usize, pages: usize) -> (TestServer, Vec<(String, Problem)>) {
    let nodes = vec![Node::FREE; nodes].leak();
    let clients = vec![Client::NEW; 3].leak();
    let mut server = Server::new(nodes, clients, heap(pages), image.leak(), 1);
    let mut problems = Vec::new();
    server.load(|name, problem| {
        problems.push((String::from_utf8_lossy(name).into_owned(), problem));
    });
    for (i, path) in (0..).zip(["/var", "/etc"]) {
        let grant = server.grant(path.as_bytes(), BOTH).unwrap();
        assert_eq!(server.adopt(0, grant), Ok(i));
    }
    (server, problems)
}

fn server() -> TestServer {
    server_with(Vec::new(), 64, 64).0
}

/// Shorter calls for the tests, all from client 0 unless they say otherwise.
impl TestServer {
    fn o(&mut self, at: u64, path: &str, flags: u64) -> Result<u64, Failure> {
        self.open(0, at, path.as_bytes(), flags, 5)
    }

    fn put(&mut self, open: u64, offset: u64, bytes: &[u8]) -> Result<(usize, u64), Failure> {
        self.write(0, open, Some(offset), bytes.len(), 6, |at, to| {
            to.copy_from_slice(&bytes[at..at + to.len()]);
        })
    }

    fn get(
        &mut self,
        client: usize,
        open: u64,
        offset: u64,
        length: usize,
    ) -> Result<Vec<u8>, Failure> {
        let mut all = vec![0xbb; length];
        let count = self.read(client, open, offset, length, |at, from| {
            all[at..at + from.len()].copy_from_slice(from);
        })?;
        all.truncate(count);
        Ok(all)
    }

    fn make(&mut self, path: &str, contents: &str) {
        let file = self.o(0, path, NEW | flags::EXCLUSIVE).unwrap();
        assert_eq!(
            self.put(file, 0, contents.as_bytes()).unwrap().0,
            contents.len()
        );
        self.close(0, file).unwrap();
    }

    fn contents(&mut self, at: u64, path: &str) -> Result<String, Failure> {
        let file = self.o(at, path, R)?;
        let bytes = self.get(0, file, 0, 100_000);
        self.close(0, file).unwrap();
        bytes.map(|bytes| String::from_utf8(bytes).unwrap())
    }

    fn dir(&mut self, path: &str) -> Result<(), Failure> {
        self.make_directory(0, 0, path.as_bytes(), 7)
    }

    fn rm(&mut self, path: &str) -> Result<(), Failure> {
        self.remove(0, 0, path.as_bytes(), node::FILE, 8)
    }

    fn chmod(&mut self, at: u64, path: &str, mode: u16) -> Result<(), Failure> {
        self.set_mode(0, at, path.as_bytes(), mode, 8)
    }

    fn mode(&self, at: u64, path: &str) -> u16 {
        self.status(0, at, path.as_bytes()).unwrap().mode
    }

    fn rmdir(&mut self, path: &str) -> Result<(), Failure> {
        self.remove(0, 0, path.as_bytes(), node::DIRECTORY, 8)
    }

    fn mv(&mut self, old: &str, new: &str) -> Result<(), Failure> {
        self.rename(0, (0, old.as_bytes()), (0, new.as_bytes()), 9)
    }

    /// The names in a directory, with places, from a place on.
    fn names(&self, open: u64, mut place: u64, room: usize) -> Vec<(String, u64)> {
        let mut all = Vec::new();
        loop {
            let mut bytes = Vec::new();
            let count = self.list(0, open, place, room, |at, part| {
                assert_eq!(at, bytes.len());
                bytes.extend_from_slice(part);
            });
            assert_eq!(count, Ok(bytes.len()));
            assert!(bytes.len() <= room);
            if bytes.is_empty() {
                return all;
            }
            let mut rest = &bytes[..];
            while !rest.is_empty() {
                place = u64::from_le_bytes(rest[entry::PLACE..][..8].try_into().unwrap());
                let length = usize::from(rest[entry::LENGTH]);
                let name = rest[entry::NAME..][..length].to_vec();
                all.push((String::from_utf8(name).unwrap(), place));
                rest = &rest[entry::size(length)..];
            }
        }
    }

    fn ls(&mut self, at: u64, path: &str) -> Vec<String> {
        let open = self.o(at, path, R | flags::DIRECTORY).unwrap();
        let names = self.names(open, 0, 1000);
        self.close(0, open).unwrap();
        names.into_iter().map(|(name, _)| name).collect()
    }
}

/// One entry of a tar archive.
fn tar(name: &str, kind: u8, contents: &[u8]) -> Vec<u8> {
    let mut header = [0; 512];
    let (prefix, name) = match name.len() {
        0..=100 => ("", name),
        _ => name.split_at(name[..name.len() - 1].rfind('/').unwrap()),
    };
    let name = name.trim_start_matches('/');
    header[..name.len()].copy_from_slice(name.as_bytes());
    header[124..135].copy_from_slice(format!("{:011o}", contents.len()).as_bytes());
    header[156] = kind;
    header[257..265].copy_from_slice(b"ustar\x0000");
    header[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    header[148..156].fill(b' ');
    let sum: u64 = header.iter().map(|b| u64::from(*b)).sum();
    header[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    let mut all = header.to_vec();
    all.extend_from_slice(contents);
    all.resize(all.len().next_multiple_of(512), 0);
    all
}

fn archive(entries: &[(&str, u8, &[u8])]) -> Vec<u8> {
    let mut all: Vec<u8> = Vec::new();
    for (name, kind, contents) in entries {
        all.extend(tar(name, *kind, contents));
    }
    all.resize(all.len() + 1024, 0);
    all
}

#[test]
fn only_three_directories_at_the_top() {
    let mut s = server();
    let top = s.grant(b"/", BOTH).unwrap();
    let top = s.adopt(0, top).unwrap();
    assert_eq!(s.ls(top, ""), ["usr", "etc", "var"]);
    assert_eq!(s.o(top, "bin", NEW), Err(NotAllowed));
    assert_eq!(s.make_directory(0, top, b"users", 0), Err(NotAllowed));
    assert_eq!(s.make_directory(0, top, b"var", 0), Err(Exists));
    for name in [&b"usr"[..], b"etc", b"var"] {
        let result = s.remove(0, top, name, node::DIRECTORY, 0);
        assert_eq!(result, Err(NotAllowed));
        let result = s.rename(0, (top, name), (top, b"etc/x"), 0);
        assert!(result.is_err());
    }
    // Nothing can go into /usr or change there.
    assert_eq!(s.o(top, "usr/x", NEW), Err(NotAllowed));
    s.make("x", "");
    let result = s.rename(0, (top, b"var/x"), (top, b"usr/x"), 0);
    assert_eq!(result, Err(NotAllowed));
    let result = s.rename(0, (top, b"var/x"), (top, b"x"), 0);
    assert_eq!(result, Err(NotAllowed));
    // It works in the others.
    s.rename(0, (top, b"var/x"), (top, b"etc/y"), 0).unwrap();
    assert_eq!(s.ls(1, ""), ["y"]);
}

#[test]
fn paths_stay_inside() {
    let mut s = server();
    s.dir("a").unwrap();
    s.dir("a/b").unwrap();
    s.make("a/b/f", "hi");
    let b = s.o(0, "a/b", RW | flags::DIRECTORY).unwrap();
    for good in ["f", "./f", ".//.///f", "../b/f"] {
        let expected = if good.starts_with("..") {
            Err(NotAllowed)
        } else {
            Ok("hi".into())
        };
        assert_eq!(s.contents(b, good), expected);
    }
    for good in ["a/b/f", "a/../a/b/../b/f", "a/b/../../a/b/f"] {
        assert_eq!(s.contents(0, good), Ok("hi".into()));
    }
    for outside in [
        "..",
        "../etc",
        "a/../..",
        "a/../../etc",
        "./..",
        "a/b/../../../var/a",
    ] {
        assert_eq!(s.o(0, outside, R), Err(NotAllowed), "{outside}");
        assert!(s.o(0, &format!("{outside}/new"), NEW).is_err());
        assert!(s.dir(&format!("{outside}/new")).is_err());
    }
    for (path, error) in [
        ("/", BadArgument),
        ("/var/a", BadArgument),
        ("no", NotFound),
        ("no/..", NotFound),
        ("a/no/f", NotFound),
        ("a/b/f/", NotDirectory),
        ("a/b/f/x", NotDirectory),
        ("a/b/f/..", NotDirectory),
    ] {
        assert_eq!(s.o(0, path, R), Err(error), "{path}");
    }
    let long = "x".repeat(256);
    assert_eq!(s.o(0, &long, R), Err(NameTooLong));
    assert_eq!(s.o(0, &long, NEW), Err(NameTooLong));
    s.make(&long[1..], "");
    for bad in ["", ".", "..", "a/.", "a/..", "/x", "a\0b"] {
        assert_eq!(s.dir(bad), Err(BadArgument), "{bad:?}");
        assert_eq!(s.rmdir(bad), Err(BadArgument), "{bad:?}");
        assert_eq!(s.mv(bad, "q"), Err(BadArgument), "{bad:?}");
        assert_eq!(s.mv("a", bad), Err(BadArgument), "{bad:?}");
    }
}

#[test]
fn rights_only_shrink() {
    let mut s = server();
    s.make("f", "secret");
    let only = |s: &mut TestServer, rights| {
        let grant = s.share(0, 0, rights).unwrap();
        s.adopt(1, grant).unwrap()
    };
    let reader = only(&mut s, READ);
    let writer = only(&mut s, WRITE);

    // Whoever may only read.
    let f = s.open(1, reader, b"f", R, 0).unwrap();
    assert_eq!(s.get(1, f, 0, 10).unwrap(), b"secret");
    assert_eq!(
        s.write(1, f, Some(0), 1, 0, |_, _| panic!()),
        Err(NotAllowed)
    );
    assert_eq!(s.resize(1, f, 0, 0), Err(NotAllowed));
    for flags in [RW, flags::WRITE, NEW, flags::WRITE | flags::TRUNCATE] {
        assert_eq!(s.open(1, reader, b"f", flags, 0), Err(NotAllowed));
    }
    let make = R | flags::CREATE;
    assert_eq!(s.open(1, reader, b"new", make, 0), Err(NotAllowed));
    // That's fine if there is nothing to make.
    s.open(1, reader, b"f", make, 0).unwrap();
    assert_eq!(s.make_directory(1, reader, b"d", 0), Err(NotAllowed));
    assert_eq!(s.remove(1, reader, b"f", node::FILE, 0), Err(NotAllowed));
    assert_eq!(
        s.rename(1, (reader, b"f"), (reader, b"g"), 0),
        Err(NotAllowed)
    );
    let again = s.share(1, reader, BOTH).unwrap();
    let again = s.adopt(2, again).unwrap();
    assert_eq!(s.status(2, again, b"").unwrap().rights, READ);
    assert_eq!(s.share(1, reader, WRITE), Err(NotAllowed));

    // Whoever may only write.
    assert_eq!(s.open(1, writer, b"f", R, 0), Err(NotAllowed));
    assert_eq!(s.status(1, writer, b"f"), Err(NotAllowed));
    assert_eq!(s.list(1, writer, 0, 1000, |_, _| panic!()), Err(NotAllowed));
    let f = s.open(1, writer, b"f", flags::WRITE, 0).unwrap();
    assert_eq!(s.get(1, f, 0, 10), Err(NotAllowed));
    assert_eq!(s.status(1, f, b"").unwrap().size, 6);
    // It can't move the file to where it may read.
    let etc = s.share(0, 1, BOTH).unwrap();
    let etc = s.adopt(1, etc).unwrap();
    assert_eq!(s.rename(1, (writer, b"f"), (etc, b"f"), 0), Err(NotAllowed));
    s.rename(1, (writer, b"f"), (writer, b"g"), 0).unwrap();
}

#[test]
fn numbers_mean_nothing_to_others() {
    let mut s = server();
    s.make("f", "x");
    let f = s.o(0, "f", RW).unwrap();
    for client in [1, 2] {
        for open in [0, 1, f, 127, 128, u64::MAX] {
            assert_eq!(s.get(client, open, 0, 1), Err(BadArgument));
            assert_eq!(s.close(client, open), Err(BadArgument));
        }
    }
    s.close(0, f).unwrap();
    assert_eq!(s.get(0, f, 0, 1), Err(BadArgument));
    assert_eq!(s.close(0, f), Err(BadArgument));
}

#[test]
fn grants_fit_in_a_badge_and_run_out() {
    let mut s = server();
    s.make("f", "1");
    let f = s.o(0, "f", RW).unwrap();
    let grant = s.share(0, f, READ).unwrap();
    assert!(grant.pack() < 1 << Grant::BITS);
    assert_eq!(Grant::unpack(grant.pack()), grant);
    let largest = (1 << Grant::BITS) - 1;
    assert_eq!(Grant::unpack(largest).pack(), largest);

    // The file is gone, and another gets its place in the table.
    s.close(0, f).unwrap();
    s.rm("f").unwrap();
    assert_eq!(s.adopt(1, grant), Err(NotFound));
    for i in 0..100 {
        s.make("g", &format!("{i}"));
        assert_eq!(s.adopt(1, grant), Err(NotFound));
        s.rm("g").unwrap();
    }
    // Neither do those from before a restart, or made up ones, find anything.
    assert_eq!(s.adopt(1, Grant::unpack(0)), Err(NotFound));
    assert_eq!(s.adopt(1, Grant::unpack(largest)), Err(NotFound));
    let nodes = vec![Node::FREE; 64].leak();
    let clients = vec![Client::NEW; 1].leak();
    let old = s.grant(b"/var", READ).unwrap();
    let mut new: TestServer = Server::new(nodes, clients, heap(1), &[], 1 << 20);
    assert_eq!(new.adopt(0, old), Err(NotFound));

    assert_eq!(s.grant(b"/var", 0), Err(NotAllowed));
    assert_eq!(s.grant(b"/nope", READ), Err(NotFound));
    assert_eq!(s.grant(b"/var/..", READ).map(|_| ()), Ok(()));
    assert_eq!(s.grant(b"/..", READ), Err(NotAllowed));
    assert_eq!(s.grant(b"var", READ), Err(BadArgument));
}

#[test]
fn makes_paths() {
    let mut s = server();
    assert_eq!(s.make_path(b"/var/home/me/.new", 0), Ok(()));
    let made = s.grant(b"/var/home/me/.new", BOTH).unwrap();
    // It leaves what is there alone.
    assert_eq!(s.make_path(b"/var/home/me/.new", 0), Ok(()));
    assert_eq!(s.grant(b"/var/home/me/.new", BOTH), Ok(made));
    assert_eq!(s.make_path(b"/..", 0), Err(NotAllowed));
    assert_eq!(s.make_path(b"var", 0), Err(BadArgument));
    s.make("f", "1");
    assert_eq!(s.make_path(b"/var/f/g", 0), Err(NotDirectory));
}

#[test]
fn homes_get_the_usual_directories() {
    let mut s = server();
    s.make_path(b"/var/home/me/Music/old", 0).unwrap();
    s.furnish(b"/var/home/me", 0).unwrap();
    let all = [
        ".config",
        "Desktop",
        "Documents",
        "Downloads",
        "Music",
        "Pictures",
        "Videos",
    ];
    assert_eq!(sorted(&mut s, "home/me"), all);
    assert_eq!(s.ls(0, "home/me/Music"), ["old"]);
    let list = s.contents(0, "home/me/.config/user-dirs.dirs").unwrap();
    assert!(list.starts_with("XDG_DESKTOP_DIR=\"$HOME/Desktop\"\nXDG_DOCUMENTS_DIR="));
    assert_eq!(list.lines().count(), 6);
    // What the user deletes stays away.
    s.remove(0, 0, b"home/me/Videos", node::DIRECTORY, 0)
        .unwrap();
    s.furnish(b"/var/home/me", 0).unwrap();
    assert_eq!(sorted(&mut s, "home/me"), all[..6]);
}

#[test]
fn open_flags() {
    let mut s = server();
    assert_eq!(s.o(0, "f", RW), Err(NotFound));
    let f = s.o(0, "f", NEW | flags::EXCLUSIVE).unwrap();
    s.put(f, 0, b"hello").unwrap();
    assert_eq!(s.o(0, "f", NEW | flags::EXCLUSIVE), Err(Exists));
    s.o(0, "f", NEW).unwrap();
    assert_eq!(s.contents(0, "f"), Ok("hello".into()));
    s.o(0, "f", RW | flags::TRUNCATE).unwrap();
    assert_eq!(s.contents(0, "f"), Ok("".into()));
    assert_eq!(s.o(0, "new/", NEW), Err(IsDirectory));
    assert_eq!(s.o(0, "f", R | flags::DIRECTORY), Err(NotDirectory));
    for bad in [
        0,
        flags::CREATE,
        R | flags::TRUNCATE,
        NEW | flags::DIRECTORY,
        R | flags::NAME << 1,
        R | flags::NAME | flags::CREATE,
        R | flags::NAME | flags::DIRECTORY,
        R | 1 << 40,
    ] {
        assert_eq!(s.o(0, "f", bad), Err(BadArgument), "{bad:#x}");
    }
    // Directories.
    s.dir("d").unwrap();
    assert_eq!(s.o(0, "d", RW), Err(IsDirectory));
    assert_eq!(s.o(0, "d", NEW), Err(IsDirectory));
    let d = s.o(0, "d", RW | flags::DIRECTORY).unwrap();
    s.o(d, "inside", NEW).unwrap();
    assert_eq!(s.ls(0, "d"), ["inside"]);
    let d = s.o(0, "d", R).unwrap();
    assert_eq!(s.get(0, d, 0, 1), Err(IsDirectory));
    assert_eq!(s.o(d, "more", NEW), Err(NotAllowed));
    // An empty path is the file itself.
    let again = s.o(f, "", R).unwrap();
    s.put(f, 0, b"x").unwrap();
    assert_eq!(s.get(0, again, 0, 9).unwrap(), b"x");
}

#[test]
fn too_many_open() {
    let mut s = server();
    s.make("f", "");
    for i in 2..MAX_OPEN as u64 {
        assert_eq!(s.o(0, "f", R), Ok(i));
    }
    assert_eq!(s.o(0, "f", R), Err(TooManyOpen));
    // It also doesn't make a file that it can't open.
    assert_eq!(s.o(0, "g", NEW), Err(TooManyOpen));
    s.close(0, 7).unwrap();
    assert_eq!(s.o(0, "g", R), Err(NotFound));
    assert_eq!(s.o(0, "f", R), Ok(7));
}

#[test]
fn reads_and_writes() {
    let mut s = server();
    let f = s.o(0, "f", NEW).unwrap();
    assert_eq!(s.get(0, f, 0, 10).unwrap(), b"");
    assert_eq!(s.put(f, 0, b""), Ok((0, 0)));
    assert_eq!(s.put(f, 2, b"abc"), Ok((3, 5)));
    assert_eq!(s.get(0, f, 0, 10).unwrap(), b"\0\0abc");
    assert_eq!(s.get(0, f, 4, 10).unwrap(), b"c");
    assert_eq!(s.get(0, f, 5, 10).unwrap(), b"");
    assert_eq!(s.get(0, f, u64::MAX, 10).unwrap(), b"");
    let end = s.write(0, f, None, 2, 0, |_, to| to.fill(b'!'));
    assert_eq!(end, Ok((2, 7)));
    assert_eq!(s.contents(0, "f"), Ok("\0\0abc!!".into()));

    // Across pages, and then smaller and larger again.
    let long: Vec<u8> = (0..3 * PAGE + 100)
        .map(|i| i as u8 ^ (i >> 8) as u8)
        .collect();
    s.put(f, 50, &long).unwrap();
    assert_eq!(s.get(0, f, 50, 100_000).unwrap(), long);
    assert_eq!(s.get(0, f, 4090, 20).unwrap(), long[4040..4060]);
    s.resize(0, f, 5000, 0).unwrap();
    s.resize(0, f, 9000, 0).unwrap();
    let mut expected = long[..4950].to_vec();
    expected.resize(8950, 0);
    assert_eq!(s.get(0, f, 50, 100_000).unwrap(), expected);

    assert_eq!(s.resize(0, f, MAX_SIZE + 1, 0), Err(NoSpace));
    assert_eq!(s.put(f, MAX_SIZE, b"x"), Err(NoSpace));
    assert_eq!(s.put(f, u64::MAX - 1, b"x"), Err(NoSpace));
    assert_eq!(s.put(f, u64::MAX - 1, b"xyz"), Err(NoSpace));
    s.put(f, MAX_SIZE - 1, b"x").unwrap();
    assert_eq!(s.get(0, f, MAX_SIZE - 2, 10).unwrap(), b"\0x");
}

#[test]
fn a_home_hides_what_is_private() {
    let mut server = server();
    for path in [
        "me",
        "me/.ssh",
        "me/.local",
        "me/.local/programs",
        "me/Programs",
        "me/Docs",
        "me/Docs/.git",
    ] {
        server.dir(path).unwrap();
    }
    server.make("me/.ssh/key", "secret");
    server.make("me/Programs/save", "secret");
    server.make("me/.local/programs/save", "secret");
    server.make("me/Docs/.git/config", "fine");
    server.make("me/letter", "fine");
    let home = server.o(0, "me", RW | flags::DIRECTORY).unwrap();
    let grant = server.share(0, home, BOTH | WITHOUT_PRIVATE).unwrap();
    let grant = Grant::unpack(grant.pack());
    let first = server.adopt(1, grant).unwrap();

    // Neither opening it again nor handing it on brings more.
    let again = server.open(1, first, b".", RW | flags::DIRECTORY, 5);
    let around = server.open(1, first, b"Docs/..", R | flags::DIRECTORY, 5);
    let passed = server.share(1, first, BOTH).unwrap();
    let passed = server.adopt(1, Grant::unpack(passed.pack())).unwrap();
    for home in [first, again.unwrap(), around.unwrap(), passed] {
        let mut names = Vec::new();
        let list = |_: usize, part: &[u8]| names.push(part[entry::NAME..].to_vec());
        server.list(1, home, 0, 1000, list).unwrap();
        assert_eq!(names.len(), 2);
        assert!(names[0].starts_with(b"Docs") && names[1].starts_with(b"letter"));
        for path in [
            ".ssh",
            "./.ssh/key",
            "Docs/../.ssh",
            "Programs/save",
            ".local/programs/save",
            "//Programs/",
        ] {
            let path = path.as_bytes();
            assert_eq!(server.open(1, home, path, R, 5), Err(NotAllowed));
            assert_eq!(server.status(1, home, path), Err(NotAllowed));
        }
        for path in ["letter", "Docs/.git/config"] {
            assert!(server.open(1, home, path.as_bytes(), R, 5).is_ok());
        }
    }
    let no = Err(NotAllowed);
    assert_eq!(server.make_directory(1, first, b".config", 5), no);
    assert_eq!(server.open(1, first, b".profile", NEW, 5), Err(NotAllowed));
    assert_eq!(
        server.open(1, first, b".x", RW | flags::NAME, 5),
        Err(NotAllowed)
    );
    assert_eq!(server.remove(1, first, b"Programs/save", node::FILE, 5), no);
    assert_eq!(server.set_mode(1, first, b".ssh/key", 0, 5), no);
    assert_eq!(
        server.rename(1, (first, b".ssh/key"), (first, b"key"), 5),
        no
    );
    assert_eq!(
        server.rename(1, (first, b"letter"), (first, b".profile"), 5),
        no
    );
    assert_eq!(
        server.rename(1, (first, b"letter"), (first, b"Docs/.x"), 5),
        Ok(())
    );
    // The rights are only the usual ones.
    assert_eq!(server.status(1, first, b"").unwrap().rights, BOTH);
}

#[test]
fn a_name_is_only_for_that_file() {
    const NAME: u64 = RW | flags::NAME;
    let mut server = server();
    server.dir("home").unwrap();
    server.make("home/other", "secret");
    // Client 1 gets the name of a file that isn't there yet, and nothing else.
    let name = server.o(0, "home/new", NAME).unwrap();
    let grant = server.share(0, name, BOTH).unwrap();
    let theirs = server.adopt(1, Grant::unpack(grant.pack())).unwrap();
    assert_eq!(server.status(1, theirs, b""), Err(NotFound));
    assert_eq!(server.open(1, theirs, b"", R, 5), Err(NotFound));
    assert_eq!(server.ls(0, "home"), ["other"]);
    for path in ["other", "../other", "new", "."] {
        let path = path.as_bytes();
        assert_eq!(server.open(1, theirs, path, NEW, 5), Err(NotDirectory));
        assert_eq!(server.status(1, theirs, path), Err(NotDirectory));
        assert!(server.make_directory(1, theirs, path, 5).is_err());
        assert!(server.remove(1, theirs, path, node::FILE, 5).is_err());
        assert!(server.open(1, theirs, path, NAME, 5).is_err());
    }
    assert!(server.list(1, theirs, 0, 1000, |_, _| {}).is_err());
    assert_eq!(server.read(1, theirs, 0, 9, |_, _| {}), Err(BadArgument));
    assert_eq!(server.resize(1, theirs, 9, 5), Err(BadArgument));

    // It makes the file, and can open it again.
    let file = server
        .open(1, theirs, b"", NEW | flags::EXCLUSIVE, 5)
        .unwrap();
    let write = |_: usize, to: &mut [u8]| to.copy_from_slice(b"hi");
    server.write(1, file, Some(0), 2, 5, write).unwrap();
    server.close(1, file).unwrap();
    assert_eq!(server.contents(0, "home/new"), Ok("hi".into()));
    assert_eq!(server.status(1, theirs, b"").unwrap().size, 2);
    let again = server.open(1, theirs, b"", NEW | flags::EXCLUSIVE, 5);
    assert_eq!(again, Err(Exists));
    let file = server
        .open(1, theirs, b"", NEW | flags::TRUNCATE, 5)
        .unwrap();
    server.close(1, file).unwrap();
    assert_eq!(server.contents(0, "home/new"), Ok("".into()));

    // It's still about the name if that's another file now, but never a directory.
    server.mv("home/new", "home/old").unwrap();
    assert_eq!(server.status(1, theirs, b""), Err(NotFound));
    server.dir("home/new").unwrap();
    assert_eq!(server.open(1, theirs, b"", NEW, 5), Err(NotAllowed));
    assert_eq!(server.status(1, theirs, b""), Err(NotAllowed));
    server.rmdir("home/new").unwrap();

    // Without its directory, there is no such file, and the last one to close it frees
    // both.
    server.rm("home/old").unwrap();
    server.rm("home/other").unwrap();
    server.rmdir("home").unwrap();
    assert_eq!(server.open(1, theirs, b"", NEW, 5), Err(NotFound));
    server.close(0, name).unwrap();
    assert_eq!(server.status(1, theirs, b""), Err(NotFound));
    server.close(1, theirs).unwrap();
    assert_eq!(server.adopt(1, grant), Err(NotFound));
    // 64 nodes, less those of the top and its directories.
    (0..60).for_each(|i| server.make(&format!("{i}"), ""));
    assert_eq!(server.o(0, "more", NAME), Err(NoSpace));
}

#[test]
fn a_name_takes_the_right_to_write() {
    const NAME: u64 = flags::NAME;
    let mut server = server();
    server.dir("home").unwrap();
    let grant = server.grant(b"/var/home", READ).unwrap();
    let reads = server.adopt(1, grant).unwrap();
    assert_eq!(server.open(1, reads, b"new", R | NAME, 5), Err(NotAllowed));
    assert_eq!(server.open(1, reads, b"new", RW | NAME, 5), Err(NotAllowed));
    let grant = server.grant(b"/var/home", WRITE).unwrap();
    let writes = server.adopt(1, grant).unwrap();
    assert_eq!(
        server.open(1, writes, b"new", RW | NAME, 5),
        Err(NotAllowed)
    );
    let name = server
        .open(1, writes, b"new", flags::WRITE | NAME, 5)
        .unwrap();
    assert_eq!(server.open(1, name, b"", NEW, 5), Err(NotAllowed));
    let create = flags::WRITE | flags::CREATE;
    assert!(server.open(1, name, b"", create, 5).is_ok());
    // One that may only read can't make it.
    let name = server.o(0, "home/more", R | NAME).unwrap();
    assert_eq!(server.o(name, "", R | flags::CREATE), Err(NotAllowed));

    assert_eq!(server.o(0, "home", RW | NAME), Err(IsDirectory));
    assert_eq!(server.o(0, "home/new/", RW | NAME), Err(IsDirectory));
    assert_eq!(server.o(0, "none/new", RW | NAME), Err(NotFound));
    assert_eq!(server.o(0, "x", NEW | NAME), Err(BadArgument));
    assert_eq!(server.o(0, "x", NAME), Err(BadArgument));
    let usr = server.grant(b"/usr", BOTH).unwrap();
    let usr = server.adopt(0, usr).unwrap();
    assert_eq!(server.o(usr, "x", RW | NAME), Err(NotAllowed));
}

#[test]
fn status_and_times() {
    let mut s = server();
    s.make("f", "12345");
    let f = s.status(0, 0, b"f").unwrap();
    assert_eq!(
        (f.size, f.kind, f.rights, f.modified),
        (5, node::FILE, BOTH, 6)
    );
    let top = s.status(0, 0, b"").unwrap();
    // The directory changed when the file was made, and not when it was written.
    assert_eq!((top.kind, top.modified), (node::DIRECTORY, 5));
    s.mv("f", "g").unwrap();
    assert_eq!(s.status(0, 0, b"g"), Ok(f));
    assert_eq!(s.status(0, 0, b"").unwrap().modified, 9);
    s.make("f", "");
    assert_ne!(s.status(0, 0, b"f").unwrap().number, f.number);
}

#[test]
fn removed_files_stay_while_open() {
    let mut s = server();
    s.make("f", "still here");
    let f = s.o(0, "f", RW).unwrap();
    let grant = s.share(0, f, READ).unwrap();
    let other = s.adopt(1, grant).unwrap();
    s.rm("f").unwrap();
    assert_eq!(s.rm("f"), Err(NotFound));
    s.make("f", "new");
    s.put(f, 0, b"S").unwrap();
    s.close(0, f).unwrap();
    assert_eq!(s.get(1, other, 0, 20).unwrap(), b"Still here");
    s.disconnect(1);
    assert_eq!(s.adopt(1, grant), Err(NotFound));
    assert_eq!(s.contents(0, "f"), Ok("new".into()));

    // Nothing can be added to a removed directory, since nobody could reach it.
    s.dir("d").unwrap();
    let d = s.o(0, "d", RW | flags::DIRECTORY).unwrap();
    s.rmdir("d").unwrap();
    assert_eq!(s.o(d, "x", NEW), Err(NotFound));
    assert_eq!(s.make_directory(0, d, b"x", 0), Err(NotFound));
    assert_eq!(s.rename(0, (0, b"f"), (d, b"f"), 0), Err(NotFound));
    assert_eq!(s.contents(0, "f"), Ok("new".into()));
}

#[test]
fn removes() {
    let mut s = server();
    s.dir("d").unwrap();
    s.dir("d/e/").unwrap();
    s.make("d/f", "");
    assert_eq!(s.dir("d"), Err(Exists));
    assert_eq!(s.dir("d/f"), Err(Exists));
    assert_eq!(s.dir("no/e"), Err(NotFound));
    assert_eq!(s.rm("d"), Err(IsDirectory));
    assert_eq!(s.rm("d/f/"), Err(NotDirectory));
    assert_eq!(s.rmdir("d/f"), Err(NotDirectory));
    assert_eq!(s.rmdir("d"), Err(NotEmpty));
    assert_eq!(s.remove(0, 0, b"d/f", 4, 0), Err(BadArgument));
    s.rm("d/f").unwrap();
    s.rmdir("d/e/").unwrap();
    s.rmdir("d").unwrap();
    assert!(s.ls(0, "").is_empty());
}

#[test]
fn renames() {
    let mut s = server();
    s.make("a", "a");
    s.make("b", "b");
    s.mv("a", "a").unwrap();
    s.mv("a", "b").unwrap();
    assert_eq!(s.contents(0, "b"), Ok("a".into()));
    assert_eq!(s.ls(0, ""), ["b"]);
    s.dir("d").unwrap();
    s.dir("d/e").unwrap();
    s.dir("empty").unwrap();
    assert_eq!(s.mv("b", "d"), Err(IsDirectory));
    assert_eq!(s.mv("d", "b"), Err(NotDirectory));
    assert_eq!(s.mv("empty", "d"), Err(NotEmpty));
    assert_eq!(s.mv("b", "x/"), Err(NotDirectory));
    assert_eq!(s.mv("no", "x"), Err(NotFound));
    for inside in ["d/x", "d/e", "d/e/x"] {
        assert_eq!(s.mv("d", inside), Err(BadArgument));
    }
    // What was in the way is still there after all that.
    assert_eq!(s.ls(0, ""), ["b", "d", "empty"]);
    assert_eq!(s.mv("d/e", "d"), Err(NotEmpty));
    s.mv("d", "empty").unwrap();
    s.mv("empty/", "b2/").unwrap();
    s.mv("b", "b2/e/b").unwrap();
    assert_eq!(s.contents(0, "b2/e/b"), Ok("a".into()));
    assert_eq!(s.contents(0, "b2/e/../e/b"), Ok("a".into()));
    // Between two directories that were handed over.
    s.rename(0, (0, b"b2/e"), (1, b"moved"), 0).unwrap();
    assert_eq!(s.contents(1, "moved/b"), Ok("a".into()));
    assert!(s.ls(0, "b2").is_empty());
}

#[test]
fn lists() {
    let mut s = server();
    let names: Vec<_> = (0..40).map(|i| format!("{}{i}", "n".repeat(i))).collect();
    for name in &names {
        s.make(name, "");
    }
    for room in [280, 300, 64 * 1024] {
        let found: Vec<_> = s
            .names(0, 0, room)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        assert_eq!(found, names);
    }
    assert_eq!(s.list(0, 0, 0, 8, |_, _| ()), Err(BadArgument));

    // Someone removes each file right after it's listed, or before it is.
    let (mut place, mut seen) = (0, 0);
    while let Some((name, next)) = s.names(0, place, 1000).first().cloned() {
        s.rm(&name).unwrap();
        (place, seen) = (next, seen + 1);
        if seen == 10 {
            s.rm(&names[15]).unwrap();
            s.make("late", "");
        }
    }
    assert_eq!(seen, 40);
    assert!(s.ls(0, "").is_empty());
    s.make("f", "");
    let f = s.o(0, "f", R).unwrap();
    assert_eq!(s.list(0, f, 0, 1000, |_, _| ()), Err(NotDirectory));
}

#[test]
fn running_out() {
    // Of memory.
    let (mut s, _) = server_with(Vec::new(), 64, 10);
    let f = s.o(0, "f", NEW).unwrap();
    // One of the ten is an index page.
    assert_eq!(
        s.put(f, 0, &[1; 20 * PAGE]),
        Ok((9 * PAGE, 9 * PAGE as u64))
    );
    assert_eq!(s.put(f, 9 * PAGE as u64, b"x"), Err(NoSpace));
    assert_eq!(s.put(f, 0, b"x"), Ok((1, 1)));
    let g = s.o(0, "g", NEW).unwrap();
    assert_eq!(s.put(g, 0, b"x"), Err(NoSpace));
    // Files give it back when they shrink or go, over and over.
    for _ in 0..50 {
        s.resize(0, f, PAGE as u64, 0).unwrap();
        s.put(g, 0, &[2; 8 * PAGE]).unwrap();
        s.resize(0, g, 0, 0).unwrap();
        s.make("h", "h");
        s.rm("h").unwrap();
    }
    assert_eq!(s.get(0, f, 0, 9 * PAGE).unwrap()[1..], [1; PAGE - 1]);

    // Of nodes. The top and three directories take four.
    let (mut s, _) = server_with(Vec::new(), 6, 10);
    s.make("1", "");
    for _ in 0..20 {
        s.make("2", "");
        assert_eq!(s.o(0, "3", NEW), Err(NoSpace));
        s.rm("2").unwrap();
    }
}

#[test]
fn files_from_the_image() {
    let big: Vec<u8> = (0..2 * PAGE + 9).map(|i| i as u8).collect();
    let long = format!("usr/{}/file", "long/".repeat(25));
    let image = archive(&[
        ("./", b'5', b""),
        ("./usr/", b'5', b""),
        ("./usr/share/hello", b'0', b"hi there"),
        ("etc/big", b'0', &big),
        ("etc/empty", 0, b""),
        ("var/home/neil/", b'5', b""),
        ("var/home/", b'5', b""),
        (&long, b'0', b"deep"),
    ]);
    let (mut s, problems) = server_with(image, 64, 4);
    assert_eq!(problems, []);
    let top = s.grant(b"/", BOTH).unwrap();
    let top = s.adopt(0, top).unwrap();
    assert_eq!(s.contents(top, "usr/share/hello"), Ok("hi there".into()));
    assert_eq!(s.contents(top, &long), Ok("deep".into()));
    assert_eq!(s.contents(1, "empty"), Ok("".into()));
    assert_eq!(s.ls(0, "home"), ["neil"]);

    // The system never changes.
    assert_eq!(s.o(top, "usr/share/hello", RW), Err(NotAllowed));
    assert_eq!(
        s.o(top, "usr/share", RW | flags::DIRECTORY),
        Err(NotAllowed)
    );
    let result = s.remove(0, top, b"usr/share/hello", node::FILE, 0);
    assert_eq!(result, Err(NotAllowed));
    let result = s.rename(0, (top, b"usr/share/hello"), (1, b"hello"), 0);
    assert_eq!(result, Err(NotAllowed));
    let status = s.status(0, top, b"usr/share/hello").unwrap();
    assert_eq!((status.rights, status.size, status.modified), (READ, 8, 0));

    // Settings do. The rest of the file stays as it is.
    let f = s.o(1, "big", RW).unwrap();
    assert_eq!(s.get(0, f, 0, 100_000).unwrap(), big);
    assert_eq!(s.get(0, f, 5000, 10).unwrap(), big[5000..5010]);
    s.put(f, 4095, b"XY").unwrap();
    let mut expected = big.clone();
    expected[4095..4097].copy_from_slice(b"XY");
    assert_eq!(s.get(0, f, 0, 100_000).unwrap(), expected);
}

#[test]
fn changing_image_files_without_memory() {
    let big = [7; 3 * PAGE];
    let image = archive(&[("etc/big", b'0', &big)]);
    let (mut s, _) = server_with(image, 64, 3);
    let f = s.o(1, "big", RW).unwrap();
    // It needs three pages and an index.
    assert_eq!(s.put(f, 0, b"x"), Err(NoSpace));
    assert_eq!(s.get(0, f, 0, 100_000).unwrap(), big);
    // The failed copy gave its pages back.
    s.resize(0, f, 10, 0).unwrap();
    s.put(f, 0, b"x").unwrap();
    assert_eq!(
        s.get(0, f, 0, 100).unwrap(),
        b"x\x07\x07\x07\x07\x07\x07\x07\x07\x07"
    );
    s.make("two", &"2".repeat(PAGE));
    s.make("three", "3");
}

#[test]
fn bad_images() {
    let image = archive(&[
        ("bin/sh", b'0', b"x"),
        ("readme", b'0', b"x"),
        ("etc/a", b'0', b"first"),
        ("etc/a", b'0', b"second"),
        ("etc/a/b", b'0', b"x"),
        ("usr", b'0', b"x"),
        ("etc/link", b'2', b""),
        ("etc/../usr/x", b'0', b"x"),
        ("././@LongLink", b'L', b"etc/a-very-long-name\0"),
        ("etc/a-very", b'0', b"x"),
        ("etc/last", b'0', b"ok"),
    ]);
    let whole = image.len();
    let (mut s, problems) = server_with(image.clone(), 64, 4);
    let problems: Vec<_> = problems.iter().map(|(name, p)| (&name[..], *p)).collect();
    let expected = [
        ("bin/sh", Problem::WrongPlace),
        ("readme", Problem::WrongPlace),
        ("etc/a", Problem::Twice),
        ("etc/a/b", Problem::Twice),
        ("usr", Problem::Twice),
        ("etc/link", Problem::Unsupported),
        ("etc/../usr/x", Problem::Unsupported),
        ("etc/a-very", Problem::Unsupported),
    ];
    assert_eq!(problems, expected);
    assert_eq!(s.ls(1, ""), ["a", "last"]);
    assert_eq!(s.contents(1, "a"), Ok("first".into()));

    // Whatever is cut off or flipped, it never panics.
    for length in (0..whole).step_by(97) {
        server_with(image[..length].to_vec(), 64, 4);
    }
    for i in 0..whole {
        let mut image = image.clone();
        image[i] ^= 0xff;
        server_with(image, 64, 4);
    }
    let (_, problems) = server_with(image[..700].to_vec(), 64, 4);
    assert_eq!(problems.last().unwrap().1, Problem::Damaged);
    let (_, problems) = server_with(image, 5, 4);
    assert!(problems.iter().any(|(_, p)| *p == Problem::TooMany));
}

/// Compares the pages with a plain array, for sizes that need up to three levels.
#[test]
fn pages_match_an_array() {
    let mut pages = Pages::new(heap(45));
    let mut seed = 1u64;
    let mut random = |below: u64| {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) % below
    };
    // The same in different parts of a file: at the start, and where the second and
    // third level begin.
    let bases = [
        0,
        1024 * PAGE as u64 - 20_000,
        1024 * 1024 * PAGE as u64 - 20_000,
    ];
    const SIZE: usize = 40_000;
    for round in 0..4 {
        let mut content = Content::EMPTY;
        let mut model = [[0; SIZE]; 3];
        for step in 0..400 {
            let which = random(3) as usize;
            let offset = random(SIZE as u64 - 1) as usize;
            let length = random((SIZE - offset) as u64) as usize;
            match random(10) {
                0 => {
                    pages.cut(&mut content, bases[which] + offset as u64);
                    model[which][offset..].fill(0);
                    model[which + 1..].iter_mut().for_each(|m| m.fill(0));
                }
                1..5 => {
                    let value = step as u8 | 1;
                    let place = bases[which] + offset as u64;
                    let done = pages.write(&mut content, place, length, |_, to| to.fill(value));
                    assert_eq!(done, length);
                    model[which][offset..offset + length].fill(value);
                }
                _ => {
                    let mut got = vec![0xcc; length];
                    let place = bases[which] + offset as u64;
                    pages.read(content, place, length, |at, from| {
                        got[at..at + from.len()].copy_from_slice(from);
                    });
                    assert!(
                        got == model[which][offset..offset + length],
                        "round {round}"
                    );
                }
            }
        }
        // If anything stayed behind, the later rounds would run out.
        pages.cut(&mut content, 0);
    }
}

/// The image for tests with a disk.
fn image_with_var() -> Vec<u8> {
    archive(&[
        ("etc/name", b'0', b"minux"),
        ("var/home/", b'5', b""),
        ("var/home/hello", b'0', b"from the image"),
        ("var/log/", b'5', b""),
    ])
}

/// Starts with a disk. Also returns what was left out.
fn start_with(image: Vec<u8>, nodes: usize, disk: &Fake) -> (TestServer, Vec<(String, LeftOut)>) {
    let (mut server, _) = server_with(image, nodes, 64);
    let mut left_out = Vec::new();
    let result = server.mount(open(disk), |name, why| {
        left_out.push((String::from_utf8_lossy(name).into_owned(), why));
    });
    assert_eq!(result, Ok(()));
    (server, left_out)
}

fn start(disk: &Fake) -> TestServer {
    let (server, left_out) = start_with(image_with_var(), 64, disk);
    assert_eq!(left_out, []);
    server
}

#[test]
fn files_on_a_disk_stay() {
    let disk = new_disk();
    let mut s = start(&disk);
    assert_eq!(s.contents(0, "home/hello"), Ok("from the image".into()));
    s.make("home/new", "1");
    s.make("home/gone", "2");
    s.make("home/moved", "3");
    s.make("log/replaced", "4");
    s.dir("home/me").unwrap();
    s.rm("home/gone").unwrap();
    s.rm("home/hello").unwrap();
    s.mv("home/moved", "log/replaced").unwrap();
    s.mv("home/me", "log/you").unwrap();
    let long: Vec<u8> = (0..50_000).map(|i| ((i * 7) >> 3) as u8).collect();
    let f = s.o(0, "long", NEW).unwrap();
    assert_eq!(s.put(f, 100, &long), Ok((50_000, 50_100)));
    assert_eq!(s.get(0, f, 100, 60_000).unwrap(), long);
    s.resize(0, f, 40_100, 0).unwrap();
    s.settle(5000).unwrap();
    drop(s);

    let mut s = start(&disk);
    assert_eq!(s.ls(0, "home"), ["new"]);
    assert_eq!(s.contents(0, "home/new"), Ok("1".into()));
    let mut log = s.ls(0, "log");
    log.sort();
    assert_eq!(log, ["replaced", "you"]);
    assert_eq!(s.contents(0, "log/replaced"), Ok("3".into()));
    let f = s.o(0, "long", RW).unwrap();
    assert_eq!(s.status(0, f, b"").unwrap().size, 40_100);
    assert_eq!(s.get(0, f, 100, 60_000).unwrap(), long[..40_000]);
    // The rest isn't on the disk.
    assert_eq!(s.contents(1, "name"), Ok("minux".into()));
    // Numbers of files that are gone get used again.
    s.make("home/more", "5");
    assert_eq!(s.contents(0, "home/new"), Ok("1".into()));
}

#[test]
fn dates_come_from_the_disk() {
    let disk = new_disk();
    let mut s = start_settings(&disk, DEFAULTS);
    s.make_directory(0, 0, b"d", 7000).unwrap();
    s.settle(9).unwrap();
    let s = start_settings(&disk, DEFAULTS);
    let status = s.status(0, 0, b"d").unwrap();
    assert_eq!((status.modified, status.old_date), (0, 7));
}

#[test]
fn modes_stay_and_decide_nothing() {
    let disk = new_disk();
    let mut s = start_settings(&disk, DEFAULTS);
    s.make("f", "12345");
    s.dir("d").unwrap();
    assert_eq!((s.mode(0, "f"), s.mode(0, "d")), (0o644, 0o755));
    let before = s.status(0, 0, b"f").unwrap();
    s.chmod(0, "f", 0).unwrap();
    s.chmod(0, "d", 0).unwrap();
    // Everything still works, and only the mode is different.
    assert_eq!(s.status(0, 0, b"f"), Ok(Status { mode: 0, ..before }));
    assert_eq!(s.contents(0, "f"), Ok("12345".into()));
    s.make("d/inside", "x");
    s.mv("f", "d/g").unwrap();
    s.chmod(0, "d/inside", 0o7755).unwrap();

    // Settings, which are only in the image before that.
    s.chmod(1, "name", 0o600).unwrap();
    s.chmod(1, "shell", 0o700).unwrap();
    assert_eq!(s.contents(1, "name"), Ok("default".into()));

    // It takes the right to write, and whatever the mode is, that's all that counts.
    s.chmod(0, "d/g", 0o777).unwrap();
    let grant = s.share(0, 0, READ).unwrap();
    let only_read = s.adopt(0, grant).unwrap();
    assert_eq!(s.chmod(only_read, "d/g", 0o666), Err(NotAllowed));
    assert_eq!(s.o(only_read, "d/g", RW), Err(NotAllowed));
    let usr = s.grant(b"/usr", BOTH).unwrap();
    let usr = s.adopt(0, usr).unwrap();
    assert_eq!(s.chmod(usr, "", 0o777), Err(NotAllowed));

    s.settle(9).unwrap();
    let s = start_settings(&disk, DEFAULTS);
    assert_eq!((s.mode(0, "d"), s.mode(0, "d/g")), (0, 0o777));
    assert_eq!(s.mode(0, "d/inside"), 0o1755);
    assert_eq!((s.mode(1, "name"), s.mode(1, "shell")), (0o600, 0o700));
    assert_eq!(
        (s.mode(1, "other"), s.mode(1, "shell/keys")),
        (0o644, 0o644)
    );
}

#[test]
fn directories_of_the_image_come_back() {
    let disk = new_disk();
    let mut s = start(&disk);
    s.rm("home/hello").unwrap();
    s.rmdir("home").unwrap();
    s.rmdir("log").unwrap();
    s.make("log", "in the way");
    drop(s);
    let (mut s, left_out) = start_with(image_with_var(), 64, &disk);
    assert_eq!(left_out, [("log".into(), LeftOut::InTheWay)]);
    assert!(s.ls(0, "home").is_empty());
    assert_eq!(s.contents(0, "log"), Ok("in the way".into()));
}

#[test]
fn nothing_moves_between_disk_and_memory() {
    let mut s = start(&new_disk());
    s.make("f", "");
    assert_eq!(s.rename(0, (0, b"f"), (1, b"f"), 0), Err(Elsewhere));
    assert_eq!(s.rename(0, (1, b"name"), (0, b"name"), 0), Err(Elsewhere));
    assert_eq!(s.rename(0, (1, b"name"), (1, b"other"), 0), Ok(()));
}

#[test]
fn removed_files_on_a_disk_stay_while_open() {
    let disk = new_disk();
    let mut s = start(&disk);
    let f = s.o(0, "f", NEW).unwrap();
    // More than the disk has room for if the last one stayed.
    for _ in 0..10 {
        let g = s.o(0, "g", NEW).unwrap();
        for i in 0..64 {
            s.put(g, i * 65536, &[3; 65536]).unwrap();
        }
        s.rm("g").unwrap();
        assert_eq!(s.get(0, g, 5, 1).unwrap(), [3]);
        s.close(0, g).unwrap();
    }
    s.put(f, 0, b"x").unwrap();
    let full = loop {
        match s.write(0, f, None, 65536, 0, |_, to| to.fill(1)) {
            Ok(_) => {}
            Err(failure) => break failure,
        }
    };
    assert_eq!(full, NoSpace);
    s.make("still", "");
}

#[test]
fn a_disk_that_breaks() {
    let disk = new_disk();
    let mut s = start(&disk);
    disk.works.set(false);
    assert_eq!(s.o(0, "f", NEW), Err(Failure::Broken));
    assert_eq!(s.dir("home/d"), Err(Failure::Broken));
    disk.works.set(true);
    // Nothing of that is there.
    assert_eq!(s.ls(0, ""), ["lost+found", "home", "log"]);
    s.make("f", "");

    disk.works.set(false);
    let (mut s, _) = server_with(image_with_var(), 64, 64);
    disk.works.set(true);
    let fs = open(&disk);
    disk.works.set(false);
    assert_eq!(s.mount(fs, |_, _| ()), Err(ext2::Problem::Broken));
    // Then it's all in memory.
    assert_eq!(s.contents(0, "home/hello"), Ok("from the image".into()));
    s.make("home/new", "1");
}

#[test]
fn too_many_files_on_a_disk() {
    let disk = new_disk();
    let mut s = start(&disk);
    for i in 0..20 {
        s.make(&format!("{i}"), "");
    }
    let (mut s, left_out) = start_with(image_with_var(), 20, &disk);
    assert_eq!(left_out.len(), 1);
    assert_eq!(left_out[0].1, LeftOut::TooMany);
    // The names that are missing can't be used either.
    assert_eq!(s.o(0, "19", NEW), Err(NoSpace));
    s.rm("0").unwrap();
    s.rm("1").unwrap();
    assert_eq!(s.o(0, "19", NEW), Err(Exists));
    assert_eq!(s.mv("2", "19"), Err(Exists));
}

#[test]
fn a_store_for_usr() {
    use store::{Store, list::START, make::add};
    let disk = new_disk();
    let mut fs = open(&disk);
    let large = "0123456789abcdef".repeat(1000);
    let list = {
        let mut line = |path: &str, contents: &str| {
            let file = add(&mut fs, contents.as_bytes()).unwrap();
            let hash = String::from_utf8(store::digits(&file.hash).to_vec()).unwrap();
            format!("file {hash} {} {path}\n", file.size)
        };
        let files = [line("lib/a", "one"), line("lib/b/c", &large)].concat();
        let bad = line("../etc/x", "bad");
        format!("{START}directory lib\ndirectory lib/none\n{files}{bad}oops\n")
    };
    let start = || {
        let (mut s, _) = server_with(archive(&[("etc/kept", b'0', b"yes")]), 64, 64);
        let store = Store::new(open(&disk), vec![store::Slot::EMPTY; 8].leak());
        let mut problems = Vec::new();
        let list = list.clone().into_bytes().leak();
        s.add_store(store, list, |name, problem| {
            problems.push((String::from_utf8(name.to_vec()).unwrap(), problem));
        });
        let expected = [
            ("../etc/x".into(), Problem::Unsupported),
            (String::new(), Problem::Damaged),
        ];
        assert_eq!(problems, expected);
        let usr = s.grant(b"/usr", BOTH).unwrap();
        let usr = s.adopt(0, usr).unwrap();
        (s, usr)
    };

    let (mut s, usr) = start();
    assert_eq!(s.ls(usr, "lib"), ["none", "a", "b"]);
    assert_eq!(s.contents(usr, "lib/a").unwrap(), "one");
    assert_eq!(s.contents(usr, "lib/b/c").unwrap(), large);
    assert_eq!(s.open(0, usr, b"lib/a", RW, 0), Err(NotAllowed));
    // Programs can share its memory, but not that of what can change.
    let fixed = s.open(0, usr, b"lib/b/c", flags::READ, 0).unwrap();
    let (_, size) = s.unchanging(0, fixed).unwrap();
    assert_eq!(size, large.len() as u64);
    let directory = s.unchanging(0, usr);
    assert_eq!(directory, Err(IsDirectory));
    let kept = s.open(0, 1, b"kept", flags::READ, 0).unwrap();
    assert_eq!(s.unchanging(0, kept), Err(NotAllowed));
    assert_eq!(s.contents(1, "kept").unwrap(), "yes");
    assert_eq!(s.take_damaged(), None);

    // Someone changes the second block of the large file.
    let mut data = disk.data.borrow_mut();
    let blocks = data.chunks_mut(BLOCK);
    let blocks: Vec<_> = blocks
        .filter(|block| **block == large.as_bytes()[..BLOCK])
        .collect();
    let mut blocks = blocks.into_iter();
    blocks.nth(1).unwrap()[7] ^= 1;
    drop(data);
    let (mut s, usr) = start();
    let file = s.open(0, usr, b"lib/b/c", R, 0).unwrap();
    assert!(s.get(0, file, 0, 10).is_ok());
    assert_eq!(s.get(0, file, 5000, 10).unwrap_err(), Failure::Broken);
    assert_eq!(s.take_damaged(), Some(&b"c"[..]));
    assert_eq!(s.take_damaged(), None);
    assert_eq!(s.contents(usr, "lib/a").unwrap(), "one");
}

/// Starts with defaults for `/etc`. Also returns what was left out.
fn start_settings(disk: &Fake, defaults: &[(&str, u8, &[u8])]) -> TestServer {
    let (mut s, left_out) = start_with(archive(defaults), 64, disk);
    assert_eq!(left_out, []);
    let result = s.mount_settings(|name, why| panic!("{name:?} {why:?}"));
    assert_eq!(result, Ok(()));
    s
}

const DEFAULTS: &[(&str, u8, &[u8])] = &[
    ("etc/name", b'0', b"default"),
    ("etc/other", b'0', b"other"),
    ("etc/shell/colors", b'0', b"red"),
    ("etc/shell/keys", b'0', b"abc"),
    ("etc/old/a", b'0', b"a"),
];

impl TestServer {
    /// Replaces a file's contents.
    fn set(&mut self, at: u64, path: &str, contents: &str) {
        let f = self.o(at, path, NEW | flags::TRUNCATE).unwrap();
        self.put(f, 0, contents.as_bytes()).unwrap();
        self.close(0, f).unwrap();
    }

    fn sorted(&mut self, path: &str) -> Vec<String> {
        let mut names = self.ls(1, path);
        names.sort();
        names
    }

    fn delete(&mut self, path: &str) -> Result<(), Failure> {
        let kind = match path.ends_with('/') {
            true => node::DIRECTORY,
            false => node::FILE,
        };
        self.remove(0, 1, path.trim_end_matches('/').as_bytes(), kind, 9)
    }

    fn move_setting(&mut self, old: &str, new: &str) -> Result<(), Failure> {
        self.rename(0, (1, old.as_bytes()), (1, new.as_bytes()), 9)
    }
}

#[test]
fn changed_settings_stay() {
    let disk = new_disk();
    let mut s = start_settings(&disk, DEFAULTS);
    // Changes the middle, so the rest has to come from the default.
    let f = s.o(1, "name", RW).unwrap();
    s.put(f, 2, b"F").unwrap();
    s.set(1, "shell/colors", "blue");
    s.set(1, "shell/new", "x");
    s.delete("shell/keys").unwrap();
    // None of that is in `/var`, and nobody there can get in the way.
    assert!(!s.ls(0, "").contains(&".etc".into()));
    assert_eq!(s.o(0, ".etc", NEW), Err(Exists));
    assert_eq!(s.o(0, ".etc/removed", R), Err(NotFound));
    s.make("mine", "");
    assert_eq!(s.mv("mine", ".etc"), Err(Exists));

    // An update has other defaults.
    let update: &[(&str, u8, &[u8])] = &[
        ("etc/name", b'0', b"better default"),
        ("etc/other", b'0', b"better other"),
        ("etc/shell/colors", b'0', b"green"),
        ("etc/shell/keys", b'0', b"xyz"),
        ("etc/shell/more", b'0', b"more"),
    ];
    for defaults in [DEFAULTS, update, DEFAULTS] {
        let is_update = defaults.len() == update.len() && defaults[0] == update[0];
        let mut s = start_settings(&disk, defaults);
        assert_eq!(s.contents(1, "name"), Ok("deFault".into()));
        let other = if is_update { "better other" } else { "other" };
        assert_eq!(s.contents(1, "other"), Ok(other.into()));
        assert_eq!(s.contents(1, "shell/colors"), Ok("blue".into()));
        let more: &[&str] = if is_update { &["more"] } else { &[] };
        assert_eq!(s.sorted("shell"), [&["colors"], more, &["new"]].concat());
    }
}

#[test]
fn removed_settings_stay_away() {
    let disk = new_disk();
    let mut s = start_settings(&disk, DEFAULTS);
    s.delete("old/a").unwrap();
    s.delete("old/").unwrap();
    s.set(1, "name", "changed");
    s.delete("name").unwrap();
    // A new one in its place has nothing from the default.
    s.make_directory(0, 1, b"old", 9).unwrap();
    s.set(1, "old/b", "b");
    let mut s = start_settings(&disk, DEFAULTS);
    assert_eq!(s.sorted(""), ["old", "other", "shell"]);
    assert_eq!(s.sorted("old"), ["b"]);
    // That one can go for good.
    s.delete("old/b").unwrap();
    s.delete("old/").unwrap();
    let mut s = start_settings(&disk, DEFAULTS);
    assert_eq!(s.sorted(""), ["other", "shell"]);
}

#[test]
fn moved_settings() {
    let disk = new_disk();
    let mut s = start_settings(&disk, DEFAULTS);
    s.move_setting("name", "shell/colors").unwrap();
    s.move_setting("shell/keys", "keys").unwrap();
    // Some of it is only in the image.
    assert_eq!(s.move_setting("shell", "sh"), Err(Elsewhere));
    s.make_directory(0, 1, b"mine", 9).unwrap();
    s.set(1, "mine/a", "a");
    s.move_setting("mine", "ours").unwrap();
    assert_eq!(s.rename(0, (1, b"keys"), (0, b"keys"), 9), Err(Elsewhere));
    s.make("v", "");
    assert_eq!(s.rename(0, (0, b"v"), (1, b"v"), 9), Err(Elsewhere));
    for _ in 0..2 {
        assert_eq!(s.sorted(""), ["keys", "old", "other", "ours", "shell"]);
        assert_eq!(s.sorted("shell"), ["colors"]);
        assert_eq!(s.contents(1, "shell/colors"), Ok("default".into()));
        assert_eq!(s.contents(1, "keys"), Ok("abc".into()));
        assert_eq!(s.contents(1, "ours/a"), Ok("a".into()));
        s = start_settings(&disk, DEFAULTS);
    }
    // What took the place of a default doesn't uncover it.
    s.delete("shell/colors").unwrap();
    let mut s = start_settings(&disk, DEFAULTS);
    assert_eq!(s.sorted("shell"), [""; 0]);
}

#[test]
fn settings_of_another_kind() {
    let disk = new_disk();
    let mut s = start_settings(&disk, DEFAULTS);
    s.delete("name").unwrap();
    s.make_directory(0, 1, b"name", 9).unwrap();
    s.set(1, "name/x", "x");
    s.set(1, "later", "mine");
    drop(s);
    let update: &[(&str, u8, &[u8])] =
        &[("etc/name", b'0', b"default"), ("etc/later/a", b'0', b"a")];
    let mut s = start_settings(&disk, update);
    assert_eq!(s.contents(1, "name/x"), Ok("x".into()));
    assert_eq!(s.contents(1, "later"), Ok("mine".into()));
    s.delete("later").unwrap();
    let mut s = start_settings(&disk, update);
    assert_eq!(s.sorted(""), ["name"]);
}

#[test]
fn removed_settings_stay_while_open() {
    let disk = new_disk();
    let mut s = start_settings(&disk, DEFAULTS);
    let f = s.o(1, "name", RW).unwrap();
    s.delete("name").unwrap();
    s.put(f, 0, b"D").unwrap();
    assert_eq!(s.get(0, f, 0, 10).unwrap(), b"Default");
    s.close(0, f).unwrap();
    let mut s = start_settings(&disk, DEFAULTS);
    assert_eq!(s.contents(1, "name"), Err(NotFound));
}

#[test]
fn a_power_cut_harms_no_settings() {
    for writes in 0.. {
        let disk = new_disk();
        drop(start_settings(&disk, DEFAULTS));
        disk.left.set(writes);
        let mut s = start_settings(&disk, DEFAULTS);
        s.set(1, "shell/new", "x");
        let f = s.o(1, "name", RW).unwrap();
        s.put(f, 2, b"F").unwrap();
        s.delete("shell/keys").unwrap();
        s.move_setting("other", "shell/colors").unwrap();
        s.settle(5000).unwrap();
        let was_enough = disk.left.get() > 0;
        disk.left.set(usize::MAX);

        let mut s = start_settings(&disk, DEFAULTS);
        let name = s.contents(1, "name").unwrap();
        assert!(
            ["default", "deFault"].contains(&&name[..]),
            "{writes}: {name:?}"
        );
        let keys = s.contents(1, "shell/keys");
        assert!(
            [Ok("abc".into()), Err(NotFound)].contains(&keys),
            "{writes}: {keys:?}"
        );
        // One of them always has it.
        let colors = s.contents(1, "shell/colors").unwrap();
        let other = s.contents(1, "other");
        assert!(
            ["red", "other"].contains(&&colors[..]),
            "{writes}: {colors:?}"
        );
        assert!(
            colors == "other" || other == Ok("other".into()),
            "{writes}: {other:?}"
        );
        // It still takes changes.
        s.set(1, "name", "again");
        s.delete("old/a").unwrap();
        let mut s = start_settings(&disk, DEFAULTS);
        assert_eq!(s.contents(1, "name"), Ok("again".into()));
        assert_eq!(s.ls(1, "old"), [""; 0]);
        if was_enough {
            assert!(writes > 10);
            assert_eq!((&name[..], &colors[..]), ("deFault", "other"));
            assert_eq!((keys, other), (Err(NotFound), Err(NotFound)));
            return;
        }
    }
}

/// What one program can have on the disk of the tests.
const OWN_LIMIT: usize = BLOCKS as usize / downloads::PART_OF_DISK as usize * BLOCK;

/// Has the directories of two programs, with the first one open as the result.
fn start_downloads(disk: &Fake, nodes: usize) -> (TestServer, u64) {
    let (mut s, _) = start_with(image_with_var(), nodes, disk);
    for path in [
        "home/me",
        "home/me/.local",
        "home/me/.local/programs",
        "home/me/.local/programs/a",
        "home/me/.local/programs/b",
    ] {
        assert!(matches!(s.dir(path), Ok(()) | Err(Exists)));
    }
    let a = s
        .o(0, "home/me/.local/programs/a", RW | flags::DIRECTORY)
        .unwrap();
    (s, a)
}

/// How many bytes fit in a new file.
fn fill(s: &mut TestServer, at: u64, path: &str) -> usize {
    let file = s.o(at, path, NEW).unwrap();
    let bytes = vec![1; 60_000];
    let mut done = 0;
    while let Ok((count, _)) = s.put(file, done as u64, &bytes) {
        done += count;
    }
    s.close(0, file).unwrap();
    done
}

#[test]
fn programs_cannot_fill_the_disk() {
    let disk = new_disk();
    let (mut s, a) = start_downloads(&disk, 64);
    assert_eq!(fill(&mut s, a, "big"), OWN_LIMIT);
    let small = s.o(a, "small", NEW).unwrap();
    assert_eq!(s.put(small, 0, b"x"), Err(NoSpace));
    assert_eq!(s.resize(0, small, 1, 0), Err(NoSpace));
    assert_eq!(s.make_directory(0, a, b"d", 0), Err(NoSpace));
    // What is there can still change.
    let big = s.o(a, "big", RW).unwrap();
    assert_eq!(s.put(big, 5, b"new"), Ok((3, 8)));

    // A removed file counts as long as it's open.
    s.remove(0, a, b"big", node::FILE, 0).unwrap();
    assert_eq!(s.put(small, 0, b"x"), Err(NoSpace));
    s.close(0, big).unwrap();
    assert_eq!(s.put(small, 0, b"x"), Ok((1, 1)));
    // Holes count too, and shrinking gives everything back.
    let size = OWN_LIMIT as u64;
    assert_eq!(s.resize(0, small, size + 1, 0), Err(NoSpace));
    s.resize(0, small, size, 0).unwrap();
    s.make_directory(0, a, b"d", 0).unwrap_err();
    s.resize(0, small, 1, 0).unwrap();
    s.make_directory(0, a, b"d", 0).unwrap();

    // Nobody else notices.
    assert_eq!(fill(&mut s, 0, "home/me/.local/programs/b/big"), OWN_LIMIT);
    s.rm("home/me/.local/programs/b/big").unwrap();
    assert!(fill(&mut s, 0, "home/me/big") > OWN_LIMIT);
    s.rm("home/me/big").unwrap();

    // It's the same after a restart. The small file and the directory take one block each.
    s.settle(9).unwrap();
    let (mut s, a) = start_downloads(&disk, 64);
    assert_eq!(fill(&mut s, a, "d/big"), OWN_LIMIT - 2 * BLOCK);
}

#[test]
fn programs_cannot_have_all_files() {
    let disk = new_disk();
    let (mut s, a) = start_downloads(&disk, 3000);
    let make = |s: &mut TestServer, i| {
        let file = s.open(0, a, format!("{i}").as_bytes(), NEW, 0)?;
        s.close(0, file)
    };
    for i in 0..downloads::MAX_FILES {
        make(&mut s, i).unwrap();
    }
    assert_eq!(make(&mut s, downloads::MAX_FILES), Err(NoSpace));
    assert_eq!(s.make_directory(0, a, b"d", 0), Err(NoSpace));
    s.remove(0, a, b"7", node::FILE, 0).unwrap();
    make(&mut s, downloads::MAX_FILES).unwrap();
    s.make("home/me/.local/programs/b/one", "1");
}

#[test]
fn moved_files_count_where_they_are() {
    let disk = new_disk();
    let (mut s, a) = start_downloads(&disk, 64);
    s.dir("home/me/saves").unwrap();
    let big = s.o(0, "home/me/saves/big", NEW).unwrap();
    s.resize(0, big, OWN_LIMIT as u64 + 1, 0).unwrap();
    // The user may do that, and the program can't add to it.
    s.mv("home/me/saves", "home/me/.local/programs/a/saves")
        .unwrap();
    assert_eq!(s.make_directory(0, a, b"d", 0), Err(NoSpace));
    assert_eq!(s.resize(0, big, 2 << 40, 0), Err(NoSpace));
    s.resize(0, big, OWN_LIMIT as u64, 0).unwrap();
    s.mv(
        "home/me/.local/programs/a/saves",
        "home/me/.local/programs/b/saves",
    )
    .unwrap();
    s.make_directory(0, a, b"d", 0).unwrap();
    assert_eq!(s.dir("home/me/.local/programs/b/d"), Err(NoSpace));

    // Other directories with that name are like any other.
    s.mv("home/me/.local/programs", "home/me/programs").unwrap();
    s.dir("home/me/programs/b/d").unwrap();
    s.mv("home/me/programs", "home/me/.local/programs").unwrap();
    assert_eq!(s.dir("home/me/.local/programs/b/e"), Err(NoSpace));

    // Removed while something in it is open, which then has nowhere to count.
    let file = s.o(a, "f", NEW).unwrap();
    s.rm("home/me/.local/programs/a/f").unwrap();
    s.rmdir("home/me/.local/programs/a/d").unwrap();
    s.rmdir("home/me/.local/programs/a").unwrap();
    s.close(0, a).unwrap();
    s.dir("home/me/.local/programs/c").unwrap();
    s.put(file, 0, b"still here").unwrap();
    s.close(0, file).unwrap();
    assert_eq!(fill(&mut s, 0, "home/me/.local/programs/c/big"), OWN_LIMIT);
}

#[test]
fn removes_unused_directories() {
    let mut s = server();
    let rm = |s: &mut TestServer, path: &[u8]| s.remove(0, 0, path, node::UNUSED_DIRECTORY, 0);
    s.dir("d").unwrap();
    s.make("d/f", "1");
    assert_eq!(rm(&mut s, b"d/f"), Err(NotDirectory));
    assert_eq!(rm(&mut s, b"d"), Err(NotEmpty));
    s.rm("d/f").unwrap();
    let open = s.o(0, "d", R | flags::DIRECTORY).unwrap();
    assert_eq!(rm(&mut s, b"d"), Err(NotAllowed));
    s.close(0, open).unwrap();
    rm(&mut s, b"d").unwrap();
}

/// Has files where an older version of Minux put them.
fn add_old_homes(disk: &Fake, files: &[(&str, &str)]) {
    let mut fs = open(disk);
    for (path, contents) in files {
        let (above, name) = path.rsplit_once('/').unwrap();
        let mut here = ROOT;
        for part in above.split('/') {
            let part = part.as_bytes();
            here = match fs.find(here, part).unwrap() {
                Some(found) => found,
                None => fs.create(here, part, true, 0).unwrap(),
            };
        }
        let file = fs.create(here, name.as_bytes(), false, 0).unwrap();
        let copy = |at: usize, to: &mut [u8]| {
            to.copy_from_slice(&contents.as_bytes()[at..][..to.len()]);
        };
        fs.write(file, 0, contents.len(), 0, copy).unwrap();
    }
    fs.settle(0).unwrap();
}

/// What the C library calls the directories of three programs.
const GAME: &str = "game-0123456789abcdef0123456789abcdef";
const EDITOR: &str = "editor-00000000000000000000000000000001";
const BROWSER: &str = "browser-00000000000000000000000000000002";

const OLD_HOME: &[(&str, &str)] = &[
    ("users/me/note", "still here"),
    ("users/me/.config/fish/history", "ls"),
    (
        "users/me/Programs/game-0123456789abcdef0123456789abcdef/save",
        "level 3",
    ),
];

fn sorted(s: &mut TestServer, path: &str) -> Vec<String> {
    let mut names = s.ls(0, path);
    names.sort();
    names
}

#[test]
fn old_homes_move() {
    let disk = new_disk();
    add_old_homes(&disk, OLD_HOME);
    // An empty one is in the way, and so is an empty user in there.
    add_old_homes(&disk, &[("log/x", "")]);
    let mut s = start(&disk);
    assert_eq!(sorted(&mut s, ""), ["home", "log", "lost+found"]);
    assert_eq!(s.contents(0, "home/me/note"), Ok("still here".into()));
    let history = s.contents(0, "home/me/.config/fish/history");
    assert_eq!(history, Ok("ls".into()));
    // The limit for programs also counts what was there before.
    let game = format!("home/me/.local/programs/{GAME}");
    let game = s.o(0, &game, RW | flags::DIRECTORY).unwrap();
    assert_eq!(s.contents(game, "save"), Ok("level 3".into()));
    assert_eq!(fill(&mut s, game, "big"), OWN_LIMIT - BLOCK);
    s.settle(5000).unwrap();
    // It happens once.
    let mut s = start(&disk);
    assert_eq!(sorted(&mut s, ""), ["home", "log", "lost+found"]);
    assert_eq!(sorted(&mut s, "home/me"), [".config", ".local", "note"]);
}

#[test]
fn homes_of_an_older_version_stay_apart() {
    let disk = new_disk();
    drop(start(&disk));
    add_old_homes(&disk, OLD_HOME);
    let mut s = start(&disk);
    assert_eq!(s.contents(0, "home/me/note"), Ok("still here".into()));
    drop(s);
    // Someone starts the older version, which makes another home, and then this one.
    for (number, name) in [("1", "old-home"), ("2", "old-home-2")] {
        add_old_homes(
            &disk,
            &[
                ("users/me/note", number),
                ("users/you/note", number),
                ("users/hello", number),
            ],
        );
        let (mut s, left_out) = start_with(image_with_var(), 64, &disk);
        assert_eq!(s.contents(0, "home/me/note"), Ok("still here".into()));
        let kept = format!("home/me/{name}/note");
        assert_eq!(s.contents(0, &kept), Ok(number.into()));
        assert_eq!(s.contents(0, "home/you/note"), Ok("1".into()));
        // That's the name of a file in both, so it stays.
        assert_eq!(left_out, [("hello".into(), LeftOut::InTheWay)]);
        assert_eq!(s.ls(0, "users"), ["hello"]);
        s.rm("users/hello").unwrap();
        s.settle(5000).unwrap();
    }
    let mut s = start(&disk);
    assert_eq!(sorted(&mut s, ""), ["home", "log", "lost+found"]);
    let names = [".config", ".local", "note", "old-home", "old-home-2"];
    assert_eq!(sorted(&mut s, "home/me"), names);
}

#[test]
fn something_else_is_called_home() {
    let disk = new_disk();
    add_old_homes(&disk, OLD_HOME);
    add_old_homes(&disk, &[("log/x", "")]);
    let mut fs = open(&disk);
    fs.create(ROOT, b"home", false, 0).unwrap();
    fs.settle(0).unwrap();
    let (mut s, left_out) = start_with(image_with_var(), 64, &disk);
    assert_eq!(left_out[0], ("home".into(), LeftOut::InTheWay));
    assert_eq!(s.contents(0, "users/me/note"), Ok("still here".into()));
}

#[test]
fn a_power_cut_harms_no_homes() {
    for has_journal in [true, false] {
        for has_new_home in [false, true] {
            // A journal needs more room.
            let before = new_disk_with(if has_journal { 2 * BLOCKS } else { BLOCKS });
            if has_journal {
                let mut fs = open(&before);
                fs.add_journal().unwrap();
                fs.settle(0).unwrap();
            }
            if has_new_home {
                add_old_homes(&before, &[("home/me/new", "newer")]);
            }
            add_old_homes(&before, OLD_HOME);
            add_old_homes(&before, &[("users/you/note", "yours")]);
            let mut finished = false;
            for writes in 0.. {
                let disk = Fake {
                    data: Rc::new(RefCell::new(before.data.borrow().clone())),
                    left: Rc::new(Cell::new(writes)),
                    ..before.clone()
                };
                start_with(image_with_var(), 64, &disk).0.settle(9).unwrap();
                finished |= disk.left.get() > 0;
                disk.left.set(usize::MAX);

                let (mut s, left_out) = start_with(image_with_var(), 64, &disk);
                let what = format!("journal {has_journal}, home {has_new_home}, {writes}");
                assert_eq!(left_out, [], "{what}");
                let home = match has_new_home {
                    true => "home/me/old-home",
                    false => "home/me",
                };
                for (path, contents) in OLD_HOME {
                    let mut path = path.replace("users/me", home);
                    if !has_new_home {
                        path = path.replace("Programs", ".local/programs");
                    }
                    let found = s.contents(0, &path);
                    assert_eq!(found, Ok((*contents).into()), "{what}: {path}");
                }
                assert_eq!(s.contents(0, "home/you/note"), Ok("yours".into()), "{what}");
                if has_new_home {
                    let new = s.contents(0, "home/me/new");
                    assert_eq!(new, Ok("newer".into()), "{what}");
                    assert_eq!(sorted(&mut s, "home/me"), ["new", "old-home"], "{what}");
                }
                let mut all = sorted(&mut s, "");
                all.retain(|name| name != "log" && name != "lost+found");
                assert_eq!(all, ["home"], "{what}");
                if finished {
                    assert!(writes > 3, "{what}");
                    break;
                }
            }
        }
    }
}

#[test]
fn what_programs_saved_moves() {
    let disk = new_disk();
    drop(start(&disk));
    let old = |program: &str, text: &str| {
        let path = format!("home/me/Programs/{program}/.config/save");
        add_old_homes(&disk, &[(&path, text)]);
    };
    let new = |program: &str| format!("home/me/.local/programs/{program}/.config/save");
    old(GAME, "1");
    old(EDITOR, "text");
    add_old_homes(&disk, &[("home/you/Programs/note", "mine")]);
    let mut s = start(&disk);
    assert_eq!(s.contents(0, &new(GAME)), Ok("1".into()));
    assert_eq!(s.contents(0, &new(EDITOR)), Ok("text".into()));
    assert_eq!(s.ls(0, "home/me"), [".local"]);
    // That's only a directory with the same name.
    assert_eq!(s.contents(0, "home/you/Programs/note"), Ok("mine".into()));
    assert_eq!(s.ls(0, "home/you"), ["Programs"]);
    s.settle(5000).unwrap();
    drop(s);

    // An older version starts, and the programs have nothing there and begin anew. One of them
    // was renamed since then.
    let renamed = GAME.replace("game", "fun");
    for number in ["2", "3"] {
        old(&renamed, number);
    }
    old(BROWSER, "tabs");
    let mut s = start(&disk);
    assert_eq!(s.contents(0, &new(GAME)), Ok("1".into()));
    assert_eq!(s.contents(0, &new(BROWSER)), Ok("tabs".into()));
    let kept = s.contents(0, &new(&format!("{renamed}-old")));
    assert_eq!(kept, Ok("2".into()));
    s.settle(5000).unwrap();
    drop(s);
    old(&renamed, "4");
    let mut s = start(&disk);
    let kept = s.contents(0, &new(&format!("{renamed}-old-2")));
    assert_eq!(kept, Ok("4".into()));
    assert_eq!(s.ls(0, "home/me"), [".local"]);
}

#[test]
fn what_programs_saved_stays_if_something_is_in_the_way() {
    let disk = new_disk();
    drop(start(&disk));
    let save = format!("home/me/Programs/{GAME}/save");
    add_old_homes(&disk, &[(&save, "1"), ("home/me/.local", "a file")]);
    let (mut s, left_out) = start_with(image_with_var(), 64, &disk);
    assert_eq!(left_out, [("Programs".into(), LeftOut::InTheWay)]);
    assert_eq!(s.contents(0, &save), Ok("1".into()));
}

#[test]
fn a_power_cut_harms_nothing_that_programs_saved() {
    for has_journal in [true, false] {
        let before = new_disk_with(if has_journal { 2 * BLOCKS } else { BLOCKS });
        if has_journal {
            let mut fs = open(&before);
            fs.add_journal().unwrap();
            fs.settle(0).unwrap();
        }
        start(&before).settle(9).unwrap();
        // The first is in both places.
        let all = [
            (format!("home/me/.local/programs/{GAME}/save"), "new"),
            (format!("home/me/Programs/{GAME}/save"), "old"),
            (format!("home/me/Programs/{EDITOR}/save"), "text"),
            (format!("home/me/Programs/{BROWSER}/save"), "tabs"),
        ];
        add_old_homes(
            &before,
            &all.each_ref().map(|(path, text)| (&**path, *text)),
        );
        for writes in 0.. {
            let disk = Fake {
                data: Rc::new(RefCell::new(before.data.borrow().clone())),
                left: Rc::new(Cell::new(writes)),
                ..before.clone()
            };
            start_with(image_with_var(), 64, &disk).0.settle(9).unwrap();
            let finished = disk.left.get() > 0;
            disk.left.set(usize::MAX);

            let (mut s, left_out) = start_with(image_with_var(), 64, &disk);
            let what = format!("journal {has_journal}, {writes}");
            assert_eq!(left_out, [], "{what}");
            for (program, text) in [
                (GAME, "new"),
                (&format!("{GAME}-old"), "old"),
                (EDITOR, "text"),
                (BROWSER, "tabs"),
            ] {
                let path = format!("home/me/.local/programs/{program}/save");
                assert_eq!(s.contents(0, &path), Ok(text.into()), "{what}: {path}");
            }
            assert_eq!(s.ls(0, "home/me"), [".local"], "{what}");
            assert_eq!(s.ls(0, "home/me/.local/programs").len(), 4, "{what}");
            if finished {
                assert!(writes > 3, "{what}");
                break;
            }
        }
    }
}

#[test]
fn directories_say_whose_they_are() {
    let ending = downloads::ending(GAME.as_bytes()).unwrap();
    assert_eq!(ending, b"-0123456789abcdef0123456789abcdef");
    for name in ["", "game", &GAME[4..], &GAME[..36], &GAME.to_uppercase()] {
        assert_eq!(downloads::ending(name.as_bytes()), None, "{name}");
    }
    let is_by = |name: &str| downloads::is_by(name.as_bytes(), ending);
    for end in ["", "-old", "-old-2", "-old-13"] {
        assert!(is_by(&format!("{GAME}{end}")), "{end}");
    }
    for end in ["x", "-new", "-old2", "-old-2x", "-older"] {
        assert!(!is_by(&format!("{GAME}{end}")), "{end}");
    }
    assert!(!is_by(EDITOR) && !is_by("") && !is_by(&GAME[4..]));
}

/// The home of one user on a disk of its own, which is all that the service has then.
#[test]
fn a_home_of_its_own() {
    let disk = new_disk();
    let start = || {
        let nodes = vec![Node::FREE; 64].leak();
        let clients = vec![Client::NEW; 2].leak();
        let mut s = Server::new(nodes, clients, heap(0), &[], 1);
        let slots = vec![Slot::EMPTY; 96].leak();
        let opened = Ext2::open(disk.clone(), BLOCKS, slots).unwrap();
        let report = |name: &[u8], why| panic!("{name:?} {why:?}");
        s.mount_home(b"alice", opened, report).unwrap();
        s
    };
    let mut s = start();
    s.make_path(b"/var/home/alice/a/b", 0).unwrap();
    let home = s.grant(b"/var/home/alice", BOTH).unwrap();
    let home = s.adopt(0, home).unwrap();
    let file = s.open(0, home, b"a/.etc", NEW, 0).unwrap();
    s.write(0, file, None, 3, 0, |_, to| to.copy_from_slice(b"abc"))
        .unwrap();
    s.open(0, home, b".etc", NEW, 0).unwrap();
    // What only `e2fsck` needs can't be seen.
    assert_eq!(s.status(0, home, b"lost+found"), Err(NotFound));
    // There is no other home, and nothing leads to one.
    assert_eq!(s.grant(b"/var/home/bob", BOTH), Err(NotFound));
    assert_eq!(s.make_path(b"/var/home/bob", 0), Err(NotAllowed));
    let top = s.grant(b"/", BOTH).unwrap();
    let top = s.adopt(1, top).unwrap();
    assert_eq!(
        s.make_directory(1, top, b"var/home/bob", 0),
        Err(NotAllowed)
    );
    assert_eq!(
        s.remove(1, top, b"var/home/alice", node::DIRECTORY, 0),
        Err(NotAllowed)
    );
    s.settle(0).unwrap();
    drop(s);

    // At the top of this disk is the home itself.
    let old = format!("Programs/{GAME}/save");
    add_old_homes(&disk, &[(&old, "level 3")]);
    let mut s = start();
    let home = s.grant(b"/var/home/alice", BOTH).unwrap();
    let home = s.adopt(0, home).unwrap();
    let save = format!(".local/programs/{GAME}/save");
    assert_eq!(s.contents(home, &save), Ok("level 3".into()));
    assert_eq!(s.status(0, home, b"Programs"), Err(NotFound));
    assert_eq!(s.status(0, home, b"a/.etc").unwrap().size, 3);
    assert_eq!(s.status(0, home, b".etc").unwrap().size, 0);
    assert!(s.status(0, home, b"a/b").is_ok());
}

#[test]
fn locks_take_turns() {
    use files_protocol::lock::{ASK, NONE, READ as SHARED, WRITE as ALONE};
    let (mut s, _) = server_with(Vec::new(), 64, 64);
    let var = s.grant(b"/var", BOTH).unwrap();
    let to_read = s.grant(b"/var", READ).unwrap();
    let a = s.open(0, 0, b"a", NEW, 0).unwrap();
    let other = s.adopt(1, var).unwrap();
    let b = s.open(1, other, b"a", (READ | WRITE).into(), 0).unwrap();
    let third = s.adopt(2, to_read).unwrap();
    let c = s.open(2, third, b"a", READ.into(), 0).unwrap();
    let all = (0, u64::MAX);

    assert_eq!(s.lock(0, a, (10, 20), ALONE), Ok(None));
    // A program never stops itself.
    assert_eq!(s.lock(0, a, (15, 30), SHARED), Ok(None));
    assert_eq!(s.lock(1, b, (0, 10), ALONE), Ok(None));
    assert_eq!(s.lock(1, b, (14, 16), SHARED), Ok(Some(ALONE)));
    assert_eq!(s.lock(1, b, (15, 16), SHARED), Ok(None));
    assert_eq!(s.lock(1, b, (15, 16), ALONE), Ok(Some(SHARED)));
    assert_eq!(s.lock(2, c, all, SHARED | ASK), Ok(Some(ALONE)));
    assert_eq!(s.lock(2, c, all, ALONE), Err(NotAllowed));
    assert_eq!(s.lock(2, c, (5, 5), SHARED), Err(Failure::BadArgument));

    // Out of the middle, which leaves two.
    assert_eq!(s.lock(0, a, (12, 13), NONE), Ok(None));
    assert_eq!(s.lock(1, b, (12, 13), ALONE), Ok(None));
    assert_eq!(s.lock(1, b, (11, 12), ALONE), Ok(Some(ALONE)));
    assert_eq!(s.lock(1, b, (13, 14), ALONE), Ok(Some(ALONE)));

    // Asking changes nothing.
    assert_eq!(s.lock(2, c, (100, 200), SHARED | ASK), Ok(None));
    assert_eq!(s.lock(0, a, (100, 200), ALONE), Ok(None));

    // Closing it drops all, even if it's open twice.
    let again = s.open(0, 0, b"a", READ.into(), 0).unwrap();
    s.close(0, again).unwrap();
    s.disconnect(1);
    assert_eq!(s.lock(2, c, all, SHARED), Ok(None));

    // Parts that touch become one, so this never runs out of room.
    for i in 0..1000 {
        assert_eq!(s.lock(2, c, (i, i + 1), NONE), Ok(None));
    }
    for i in 0..1000 {
        assert_eq!(s.lock(2, c, (i, i + 1), SHARED), Ok(None));
    }
    // Those that don't touch do, and then nothing changes.
    let last = (0..1000).find(|i| s.lock(0, a, (2 * i, 2 * i + 1), SHARED).is_err());
    assert_eq!(last, Some(64));
    assert_eq!(s.lock(0, a, all, NONE), Ok(None));
}

#[test]
fn free_room_goes_down_and_comes_back() {
    let disk = new_disk();
    let mut s = start(&disk);
    let [blocks, free, files, free_files] = s.room(0, 0).unwrap();
    assert_eq!(blocks, u64::from(BLOCKS));
    assert!(free > 0 && free < blocks && free_files > 0 && free_files < files);

    // It's the same disk for `/etc`.
    s.make("big", &"x".repeat(3 * BLOCK));
    let after = s.room(0, 1).unwrap();
    assert_eq!(after, [blocks, free - 3, files, free_files - 1]);
    s.rm("big").unwrap();
    s.save(0, 0).unwrap();
    assert_eq!(s.room(0, 0).unwrap(), [blocks, free, files, free_files]);

    // Nobody knows without a disk, and only what is open can ask.
    assert_eq!(server().room(0, 0), Ok([0; 4]));
    assert_eq!(s.room(0, 99), Err(BadArgument));
}
