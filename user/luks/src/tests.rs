use super::*;
use std::{format, fs, path::PathBuf, process::Command, string::String, vec};

/// A container in memory. It can stop after some number of writes.
#[derive(Clone)]
struct Fake {
    data: Vec<u8>,
    writes: usize,
    limit: usize,
}

impl Fake {
    fn new(size: u64) -> Self {
        Self {
            data: vec![0; size as usize],
            writes: 0,
            limit: usize::MAX,
        }
    }
}

impl Storage for Fake {
    fn read(&mut self, at: u64, to: &mut [u8]) -> Result<(), Failure> {
        let from = self.data.get(at as usize..).and_then(|d| d.get(..to.len()));
        to.copy_from_slice(from.ok_or(Failure::Broken)?);
        Ok(())
    }

    /// Stops between two sectors, too.
    fn write(&mut self, at: u64, from: &[u8]) -> Result<(), Failure> {
        for (i, sector) in from.chunks(BLOCK).enumerate() {
            if self.writes == self.limit {
                return Err(Failure::Broken);
            }
            self.writes += 1;
            self.data[at as usize + i * BLOCK..][..sector.len()].copy_from_slice(sector);
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), Failure> {
        Ok(())
    }
}

fn random(to: &mut [u8]) -> Result<(), Problem> {
    use std::io::Read;
    let mut file = fs::File::open("/dev/urandom").unwrap();
    file.read_exact(to).map_err(|_| Problem::NotRandom)
}

const SIZE: u64 = CONTENTS + (1 << 20);

fn new(password: &[u8]) -> (Fake, Key) {
    let mut disk = Fake::new(SIZE);
    let key = create(&mut disk, password, Cost::NONE, &mut random).unwrap();
    (disk, key)
}

#[test]
fn only_the_password_unlocks() {
    let (mut disk, key) = new(b"secret");
    assert_eq!(unlock(&mut disk, b"secret").unwrap(), key);
    for wrong in [&b""[..], b"Secret", b"secret ", b"secret\0"] {
        assert_eq!(unlock(&mut disk, wrong), Err(Problem::WrongPassword));
    }
    // Nor is the key or the password in there as it is.
    assert!(!disk.data.windows(8).any(|part| part == &key[..8]));
    assert!(!disk.data.windows(6).any(|part| part == b"secret"));
    let (_, other) = new(b"secret");
    assert_ne!(key, other);
}

#[test]
fn contents_come_back() {
    let (mut disk, key) = new(b"a");
    let contents = open(&mut disk, &key).unwrap();
    let text = [7; BLOCK];
    let (mut first, mut second) = (text, text);
    contents.encrypt(0, &mut first);
    contents.encrypt(1, &mut second);
    assert!(first != text && first != second);
    contents.decrypt(1, &mut second);
    assert_eq!(second, text);
    let (_, other) = new(b"a");
    assert!(open(&mut disk, &other).is_err());
}

#[test]
fn a_new_password_replaces_the_old_one() {
    let (mut disk, key) = new(b"one");
    let mut old = b"one".to_vec();
    for i in 0..20 {
        let next = format!("password {i}").into_bytes();
        let wrong = change_password(&mut disk, b"no", b"x", Cost::NONE, &mut random);
        assert_eq!(wrong, Err(Problem::WrongPassword));
        change_password(&mut disk, &old, &next, Cost::NONE, &mut random).unwrap();
        assert_eq!(unlock(&mut disk, &old), Err(Problem::WrongPassword));
        assert_eq!(unlock(&mut disk, &next).unwrap(), key);
        old = next;
    }
}

#[test]
fn a_change_can_stop_anywhere() {
    let (disk, key) = new(b"old");
    let mut whole = disk.clone();
    let start = whole.writes;
    change_password(&mut whole, b"old", b"new", Cost::NONE, &mut random).unwrap();
    let (mut before, mut after) = (0, 0);
    for limit in start..whole.writes {
        let mut disk = disk.clone();
        disk.limit = limit;
        assert!(change_password(&mut disk, b"old", b"new", Cost::NONE, &mut random).is_err());
        disk.limit = usize::MAX;
        let works = |disk: &mut Fake, password: &[u8]| match unlock(disk, password) {
            Ok(found) => found == key,
            Err(problem) => {
                assert_eq!(problem, Problem::WrongPassword);
                false
            }
        };
        let (old, new) = (works(&mut disk, b"old"), works(&mut disk, b"new"));
        assert!(old != new, "after {limit} writes: {old} {new}");
        *if old { &mut before } else { &mut after } += 1;
        // The next change works, and leaves only its own password.
        let current: &[u8] = if old { b"old" } else { b"new" };
        change_password(&mut disk, current, b"third", Cost::NONE, &mut random).unwrap();
        assert!(works(&mut disk, b"third") && !works(&mut disk, current));
        assert!(Header::read(&mut disk).unwrap().1);
    }
    assert!(before > 0 && after > 0);
}

#[test]
fn a_destroyed_key_is_gone() {
    let (mut disk, _) = new(b"a");
    let old = disk.data.clone();
    destroy(&mut disk, &mut random).unwrap();
    assert_eq!(unlock(&mut disk, b"a"), Err(Problem::Damaged));
    for (at, (new, old)) in disk.data.chunks(BLOCK).zip(old.chunks(BLOCK)).enumerate() {
        let is_contents = (at * BLOCK) as u64 >= CONTENTS;
        assert_eq!(new == old, is_contents);
    }
}

#[test]
fn damage_is_noticed() {
    let (disk, key) = new(b"a");
    for at in [0, 100, 5000, HEADER, HEADER + 5000] {
        let mut disk = disk.clone();
        disk.data[at] ^= 1;
        assert_eq!(unlock(&mut disk, b"a").unwrap(), key, "{at}");
    }
    let mut both = disk.clone();
    both.data[5000] ^= 1;
    both.data[HEADER + 5000] ^= 1;
    assert_eq!(unlock(&mut both, b"a"), Err(Problem::Damaged));
    assert_eq!(unlock(&mut Fake::new(SIZE), b"a"), Err(Problem::Damaged));
    // Headers that make no sense, but have the right checksum.
    let paths = [
        (
            "/keyslots/0/kdf/memory",
            serde_json::json!(4_000_000_000u32),
        ),
        ("/keyslots/0/kdf/time", serde_json::json!(0)),
        ("/keyslots/0/kdf/salt", serde_json::json!("?")),
        ("/keyslots/0/area/offset", serde_json::json!("99999999999")),
        ("/keyslots", serde_json::json!([])),
        ("/digests", serde_json::json!({})),
    ];
    for (path, value) in paths {
        let mut disk = disk.clone();
        let (mut header, _) = Header::read(&mut disk).unwrap();
        header.replace(path, value);
        header.write(&mut disk, &mut random).unwrap();
        assert!(unlock(&mut disk, b"a").is_err(), "{path}");
        let changed = change_password(&mut disk, b"a", b"b", Cost::NONE, &mut random);
        assert!(changed.is_err(), "{path}");
    }
}

// Linux's own tool, if this computer has it.

fn cryptsetup(arguments: &[&str], input: &str) -> Option<bool> {
    use std::io::Write;
    let mut command = Command::new("cryptsetup");
    command.args(arguments).stdin(std::process::Stdio::piped());
    let mut child = command.spawn().ok()?;
    child.stdin.take()?.write_all(input.as_bytes()).unwrap();
    Some(child.wait().unwrap().success())
}

fn place(name: &str) -> (PathBuf, String) {
    let path = std::env::temp_dir().join(format!("minux-luks-{}-{name}", std::process::id()));
    let text = path.to_str().unwrap().into();
    (path, text)
}

#[test]
fn linux_opens_ours() {
    let (path, text) = place("ours");
    let mut disk = Fake::new(SIZE);
    create(&mut disk, b"secret", Cost::NORMAL, &mut random).unwrap();
    change_password(&mut disk, b"secret", b"better", Cost::NONE, &mut random).unwrap();
    fs::write(&path, &disk.data).unwrap();
    let test = ["open", "--test-passphrase", "--key-file", "-", &text];
    if let Some(works) = cryptsetup(&test, "better") {
        assert!(works);
        assert_eq!(cryptsetup(&test, "secret"), Some(false));
        // It adds a way to unlock, and ours finds that, and leaves it alone.
        let (new_path, new) = place("password");
        fs::write(&new_path, "from linux").unwrap();
        let cost = ["--pbkdf-memory", "32", "--pbkdf-force-iterations", "4"];
        let add = [
            &["luksAddKey", "-q", "--key-file", "-"][..],
            &cost,
            &[text.as_str(), new.as_str()],
        ];
        assert_eq!(cryptsetup(&add.concat(), "better"), Some(true));
        disk.data = fs::read(&path).unwrap();
        let key = unlock(&mut disk, b"from linux").unwrap();
        assert_eq!(unlock(&mut disk, b"better").unwrap(), key);
        change_password(&mut disk, b"better", b"best", Cost::NONE, &mut random).unwrap();
        assert_eq!(unlock(&mut disk, b"from linux").unwrap(), key);
        fs::write(&path, &disk.data).unwrap();
        assert_eq!(cryptsetup(&test, "best"), Some(true));
        assert_eq!(cryptsetup(&test, "from linux"), Some(true));
        fs::remove_file(new_path).unwrap();
    }
    fs::remove_file(path).unwrap();
}

#[test]
fn ours_opens_those_of_linux() {
    let (path, text) = place("theirs");
    fs::write(&path, vec![0; 20 << 20]).unwrap();
    let make = [
        &["luksFormat", "-q", "--type", "luks2", "--key-file", "-"][..],
        &["--cipher", "aes-xts-plain64", "--key-size", "512"],
        &["--sector-size", "4096", "--pbkdf-memory", "1024"],
        &["--pbkdf-force-iterations", "4", &text],
    ];
    if cryptsetup(&make.concat(), "secret").is_some() {
        let mut disk = Fake::new(0);
        disk.data = fs::read(&path).unwrap();
        let key = unlock(&mut disk, b"secret").unwrap();
        assert_eq!(unlock(&mut disk, b"other"), Err(Problem::WrongPassword));
        assert_eq!(open(&mut disk, &key).unwrap().place(0), 16 << 20);
    }
    fs::remove_file(path).unwrap();
}
